use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const ERROR_BACKOFF: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) struct MountDiff {
    pub changed: bool,
    pub added: bool,
}

#[derive(Default)]
#[allow(dead_code)]
pub(crate) struct MountGeneration {
    current: AtomicU64,
    target_add: AtomicU64,
}

impl MountGeneration {
    #[allow(dead_code)]
    pub(crate) fn record_change(&self, added: bool) -> u64 {
        let next = self.current.fetch_add(1, Ordering::AcqRel) + 1;
        if added {
            self.target_add.fetch_max(next, Ordering::AcqRel);
        }
        next
    }

    #[allow(dead_code)]
    pub(crate) fn current(&self) -> u64 {
        self.current.load(Ordering::Acquire)
    }

    #[allow(dead_code)]
    pub(crate) fn target_add(&self) -> u64 {
        self.target_add.load(Ordering::Acquire)
    }
}

fn is_removable_media_mount_point(mount_point: &str) -> bool {
    let Some(rest) = mount_point.strip_prefix("/run/media/") else {
        return false;
    };
    let mut parts = rest.split('/');
    let (Some(user), Some(volume), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !user.is_empty()
        && !volume.is_empty()
        && user != "."
        && user != ".."
        && volume != "."
        && volume != ".."
}

fn removable_media_entries(mounts: &str) -> BTreeSet<(&str, &str)> {
    mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let source = fields.next()?;
            let mount_point = fields.next()?;
            fields.next()?;
            (!source.is_empty() && is_removable_media_mount_point(mount_point))
                .then_some((source, mount_point))
        })
        .collect()
}

#[allow(dead_code)]
pub(crate) fn diff_mounts(previous: &str, current: &str) -> MountDiff {
    let prev = removable_media_entries(previous);
    let curr = removable_media_entries(current);
    let added = curr.iter().any(|entry| !prev.contains(entry));
    let removed = prev.iter().any(|entry| !curr.contains(entry));
    MountDiff {
        changed: added || removed,
        added,
    }
}

#[allow(dead_code)]
pub(crate) struct MountWatcher {
    stop: Arc<AtomicBool>,
    stop_signal: OwnedFd,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl MountWatcher {
    #[allow(dead_code)]
    pub(crate) fn start(
        mounts_path: &Path,
        generation: Arc<MountGeneration>,
        on_add: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let mut mounts = File::open(mounts_path)?;
        let mut previous = read_mount_snapshot(&mut mounts)?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let stop_fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if stop_fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let stop_signal = unsafe { OwnedFd::from_raw_fd(stop_fd) };
        let thread_signal = stop_signal.try_clone()?;
        let thread = thread::Builder::new()
            .name("sdh-ludusavi-mount-watch".to_owned())
            .spawn(move || {
                let mut descriptors = [
                    libc::pollfd {
                        fd: mounts.as_raw_fd(),
                        events: libc::POLLPRI,
                        revents: 0,
                    },
                    libc::pollfd {
                        fd: thread_signal.as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    },
                ];
                while !thread_stop.load(Ordering::Acquire) {
                    descriptors[0].revents = 0;
                    descriptors[1].revents = 0;
                    let ready = unsafe { libc::poll(descriptors.as_mut_ptr(), 2, -1) };
                    if ready < 0 {
                        let error = io::Error::last_os_error();
                        if error.raw_os_error() == Some(libc::EINTR) {
                            continue;
                        }
                        log::debug!("Mount watcher poll failed: {error}");
                        if wait_backoff_or_stop(
                            thread_signal.as_raw_fd(),
                            &thread_stop,
                            ERROR_BACKOFF,
                        ) {
                            break;
                        }
                        continue;
                    }
                    if descriptors[1].revents & libc::POLLIN != 0
                        || thread_stop.load(Ordering::Acquire)
                    {
                        break;
                    }
                    if descriptors[0].revents & libc::POLLPRI == 0 {
                        if descriptors[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)
                            != 0
                            && wait_backoff_or_stop(
                                thread_signal.as_raw_fd(),
                                &thread_stop,
                                ERROR_BACKOFF,
                            )
                        {
                            break;
                        }
                        continue;
                    }
                    let Ok(snapshot) = read_mount_snapshot(&mut mounts) else {
                        log::debug!("Mount watcher failed to read mount snapshot");
                        if wait_backoff_or_stop(
                            thread_signal.as_raw_fd(),
                            &thread_stop,
                            ERROR_BACKOFF,
                        ) {
                            break;
                        }
                        continue;
                    };
                    if snapshot == previous {
                        continue;
                    }
                    let diff = diff_mounts(&previous, &snapshot);
                    previous = snapshot;
                    if diff.changed && !thread_stop.load(Ordering::Acquire) {
                        generation.record_change(diff.added);
                        if diff.added {
                            on_add();
                        }
                    }
                }
            })?;
        Ok(Self {
            stop,
            stop_signal,
            thread: Mutex::new(Some(thread)),
        })
    }

    #[allow(dead_code)]
    pub(crate) fn signal_stop(&self) {
        self.stop.store(true, Ordering::Release);
        let wake = 1_u64;
        let _ = unsafe {
            libc::write(
                self.stop_signal.as_raw_fd(),
                (&wake as *const u64).cast(),
                std::mem::size_of::<u64>(),
            )
        };
    }

    #[allow(dead_code)]
    pub(crate) fn stop_until(&self, deadline: Instant) -> bool {
        self.signal_stop();
        let mut thread = self
            .thread
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(join) = thread.take() else {
            return true;
        };
        while !join.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        if join.is_finished() {
            join.join().is_ok()
        } else {
            *thread = Some(join);
            false
        }
    }
}

impl Drop for MountWatcher {
    fn drop(&mut self) {
        self.signal_stop();
    }
}

fn read_mount_snapshot(file: &mut File) -> io::Result<String> {
    file.seek(SeekFrom::Start(0))?;
    let mut snapshot = String::new();
    file.read_to_string(&mut snapshot)?;
    Ok(snapshot)
}

fn wait_backoff_or_stop(signal_fd: RawFd, stop: &AtomicBool, backoff: Duration) -> bool {
    if stop.load(Ordering::Acquire) {
        return true;
    }
    let deadline = Instant::now() + backoff;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return stop.load(Ordering::Acquire);
        }
        let timeout_ms = i32::try_from(remaining.as_millis()).unwrap_or(i32::MAX);
        let mut fd = libc::pollfd {
            fd: signal_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut fd, 1, timeout_ms) };
        if stop.load(Ordering::Acquire) || (ready > 0 && fd.revents & libc::POLLIN != 0) {
            return true;
        }
        if ready == 0 {
            return stop.load(Ordering::Acquire);
        }
        if ready < 0 && io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return stop.load(Ordering::Acquire);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        os::fd::{AsRawFd, FromRawFd, OwnedFd},
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        thread,
        time::{Duration, Instant},
    };

    use super::{MountDiff, MountGeneration, MountWatcher, diff_mounts, wait_backoff_or_stop};

    const BASE_MOUNTS: &str = "\
/dev/nvme0n1p8 / ext4 rw,relatime 0 0
tmpfs /run/user/1000 tmpfs rw,nosuid,nodev,relatime 0 0
/dev/sda1 /media/usb ext4 rw,relatime 0 0
/dev/mmcblk0p1 /run/jupiter-automount-1234.tmp btrfs rw,relatime 0 0
";

    #[test]
    fn detects_steamos_bazzite_armada_and_escaped_space_adds() {
        for (source, target) in [
            ("/dev/mmcblk0p1", "/run/media/deck/SD"),
            ("/dev/sda1", "/run/media/gamer/Games"),
            ("/dev/nvme1n1p1", "/run/media/armada/1234-ABCD"),
            ("/dev/mmcblk0p1", "/run/media/deck/My\\040SD\\040Card"),
        ] {
            let current = format!("{BASE_MOUNTS}{source} {target} ext4 rw,relatime 0 0\n");
            assert_eq!(
                diff_mounts(BASE_MOUNTS, &current),
                MountDiff {
                    changed: true,
                    added: true,
                },
                "expected add for {source} -> {target}"
            );
        }
    }

    #[test]
    fn removal_counts_as_change_not_add() {
        let with_sd = format!("{BASE_MOUNTS}/dev/mmcblk0p1 /run/media/deck/SD ext4 rw 0 0\n");
        assert_eq!(
            diff_mounts(&with_sd, BASE_MOUNTS),
            MountDiff {
                changed: true,
                added: false,
            }
        );
    }

    #[test]
    fn different_device_or_stacked_mount_at_same_mount_point_counts_as_add() {
        let first = format!("{BASE_MOUNTS}/dev/sda1 /run/media/deck/USB ext4 rw 0 0\n");
        let replaced = format!("{BASE_MOUNTS}/dev/sdb1 /run/media/deck/USB ext4 rw 0 0\n");
        assert_eq!(
            diff_mounts(&first, &replaced),
            MountDiff {
                changed: true,
                added: true,
            }
        );

        let autofs = format!("{BASE_MOUNTS}systemd-1 /run/media/deck/SD autofs rw 0 0\n");
        let stacked = format!("{autofs}/dev/mmcblk0p1 /run/media/deck/SD ext4 rw 0 0\n");
        assert_eq!(
            diff_mounts(&autofs, &stacked),
            MountDiff {
                changed: true,
                added: true,
            }
        );
    }

    #[test]
    fn ignores_non_matching_paths_and_unchanged_tables() {
        let ignored_additions = format!(
            "{BASE_MOUNTS}\
/dev/mmcblk0p1 /run/media/deck/SD/steamapps/compatdata ext4 rw 0 0
/dev/mmcblk0p1 /run/media/deck/SD/ ext4 rw 0 0
/dev/mmcblk0p1 /run/media/deck ext4 rw 0 0
/dev/mmcblk0p1 /run/media//SD ext4 rw 0 0
/dev/mmcblk0p1 /run/media/deck/.. ext4 rw 0 0
/dev/mmcblk0p1 /run/jupiter-automount-x.tmp btrfs rw 0 0
/dev/sdb1 /media/usb2 ext4 rw 0 0
tmpfs /run/user/1001 tmpfs rw 0 0
"
        );
        assert_eq!(
            diff_mounts(BASE_MOUNTS, &ignored_additions),
            MountDiff {
                changed: false,
                added: false,
            }
        );

        let with_sd = format!("{BASE_MOUNTS}/dev/mmcblk0p1 /run/media/deck/SD ext4 rw 0 0\n");
        assert_eq!(
            diff_mounts(&with_sd, &with_sd),
            MountDiff {
                changed: false,
                added: false,
            }
        );
    }

    #[test]
    fn mount_generation_tracks_current_and_target_add_separately() {
        let generation = MountGeneration::default();
        assert_eq!(generation.current(), 0);
        assert_eq!(generation.target_add(), 0);

        assert_eq!(generation.record_change(true), 1);
        assert_eq!(generation.current(), 1);
        assert_eq!(generation.target_add(), 1);

        assert_eq!(generation.record_change(false), 2);
        assert_eq!(generation.current(), 2);
        assert_eq!(generation.target_add(), 1);

        assert_eq!(generation.record_change(true), 3);
        assert_eq!(generation.current(), 3);
        assert_eq!(generation.target_add(), 3);
    }

    #[test]
    fn watcher_returns_error_when_mounts_path_is_missing() {
        let generation = Arc::new(MountGeneration::default());
        let result = MountWatcher::start(
            Path::new("/nonexistent/sdh-ludusavi-mounts"),
            generation,
            || {},
        );
        assert!(result.is_err());
    }

    #[test]
    fn watcher_starts_on_proc_mounts_and_stops_promptly_via_eventfd() {
        let generation = Arc::new(MountGeneration::default());
        let watcher =
            MountWatcher::start(Path::new("/proc/self/mounts"), generation, || {}).unwrap();
        let started = Instant::now();
        assert!(watcher.stop_until(Instant::now() + Duration::from_secs(1)));
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "expected prompt eventfd shutdown, took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn watcher_backoff_wakes_immediately_on_stop_signal() {
        let raw_fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        assert!(raw_fd >= 0);
        let signal = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        let worker_signal = signal.try_clone().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);

        let started = Instant::now();
        let handle = thread::spawn(move || {
            wait_backoff_or_stop(
                worker_signal.as_raw_fd(),
                &worker_stop,
                Duration::from_secs(5),
            )
        });
        thread::sleep(Duration::from_millis(30));
        stop.store(true, Ordering::Release);
        let wake = 1_u64;
        unsafe {
            libc::write(
                signal.as_raw_fd(),
                (&wake as *const u64).cast(),
                std::mem::size_of::<u64>(),
            );
        }
        assert!(handle.join().unwrap());
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "expected backoff to wake immediately, took {:?}",
            started.elapsed()
        );
    }
}
