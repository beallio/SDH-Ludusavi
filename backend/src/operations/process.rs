use super::*;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

pub(crate) struct PidFd(OwnedFd);

impl PidFd {
    pub(crate) fn open(pid: i32) -> Option<Self> {
        if pid <= 1 {
            return None;
        }
        let raw =
            unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0 as libc::c_uint) };
        if raw >= 0 {
            Some(Self(unsafe { OwnedFd::from_raw_fd(raw as RawFd) }))
        } else {
            None
        }
    }

    pub(crate) fn wait_readable(&self, max_wait: Duration) {
        if max_wait.is_zero() {
            return;
        }
        let deadline = Instant::now() + max_wait;
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let remaining = deadline - now;
            let timeout_ms =
                i32::try_from(remaining.as_millis().clamp(1, i32::MAX as u128)).unwrap_or(i32::MAX);
            let mut pfd = libc::pollfd {
                fd: self.0.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if rc < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            break;
        }
    }
}

pub(crate) struct ProcessGroupCompletion {
    pid: Option<i32>,
    confirmed: bool,
    groups: Option<Arc<Mutex<BTreeSet<i32>>>>,
    child: Option<Child>,
    pidfd: Option<PidFd>,
    readers: ProcessReaders,
}

impl ProcessGroupCompletion {
    pub(crate) fn confirmed() -> Self {
        Self {
            pid: None,
            confirmed: true,
            groups: None,
            child: None,
            pidfd: None,
            readers: (None, None),
        }
    }

    #[cfg(test)]
    pub(crate) fn pending(pid: i32) -> Self {
        Self {
            pid: Some(pid),
            confirmed: false,
            groups: None,
            child: None,
            pidfd: None,
            readers: (None, None),
        }
    }

    fn track(&mut self, pid: i32, groups: Arc<Mutex<BTreeSet<i32>>>, child: Child) {
        self.pid = Some(pid);
        self.confirmed = false;
        self.groups = Some(groups);
        self.child = Some(child);
        self.pidfd = PidFd::open(pid);
    }

    fn pidfd(&self) -> Option<&PidFd> {
        self.pidfd.as_ref()
    }

    fn close_pidfd(&mut self) {
        self.pidfd = None;
    }

    fn child_mut(&mut self) -> &mut Child {
        self.child
            .as_mut()
            .expect("tracked process group has child")
    }

    fn set_stdout_reader(&mut self, reader: ProcessOutputReader) {
        self.readers.0 = Some(reader);
    }

    fn set_stderr_reader(&mut self, reader: ProcessOutputReader) {
        self.readers.1 = Some(reader);
    }

    fn take_stdout_reader(&mut self) -> Option<ProcessOutputReader> {
        self.readers.0.take()
    }

    fn take_stderr_reader(&mut self) -> Option<ProcessOutputReader> {
        self.readers.1.take()
    }

    fn confirm_exit(&mut self) {
        self.close_pidfd();
        if let (Some(pid), Some(groups)) = (self.pid, &self.groups) {
            lock(groups).remove(&pid);
        }
        self.confirmed = true;
    }

    pub(crate) fn wait(&mut self, cancellation: Option<&AtomicBool>) {
        if !self.confirmed
            && let Some(pid) = self.pid
        {
            let mut leader_reaped = false;
            while group_exists(pid) {
                if cancellation.is_some_and(|token| token.load(Ordering::Acquire)) {
                    let _ = signal_group(pid, libc::SIGKILL);
                }
                if !leader_reaped
                    && let Some(child) = self.child.as_mut()
                    && matches!(child.try_wait(), Ok(Some(_)))
                {
                    leader_reaped = true;
                    self.close_pidfd();
                }
                if !group_exists(pid) {
                    break;
                }
                if !leader_reaped && let Some(pidfd) = self.pidfd.as_ref() {
                    pidfd.wait_readable(Duration::from_millis(10));
                } else {
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
        self.reap_child();
        if !self.confirmed {
            self.confirm_exit();
        }
        if let Some(reader) = self.readers.0.take() {
            let _ = reader.join();
        }
        if let Some(reader) = self.readers.1.take() {
            let _ = reader.join();
        }
    }

    fn reap_child(&mut self) {
        self.close_pidfd();
        if let Some(child) = self.child.as_mut() {
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
    }
}

impl Drop for ProcessGroupCompletion {
    fn drop(&mut self) {
        let cancellation = AtomicBool::new(true);
        self.wait(Some(&cancellation));
    }
}

#[derive(Default)]
pub(super) struct ProcessManager {
    pub(super) stopping: AtomicBool,
    groups: Arc<Mutex<BTreeSet<i32>>>,
    #[cfg(test)]
    fail_reader_at: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    reader_attempt: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    pub(super) after_track_hook: Mutex<Option<AfterTrackHook>>,
}

impl ProcessManager {
    fn spawn_output_reader(
        &self,
        pipe: impl Read + Send + 'static,
    ) -> io::Result<ProcessOutputReader> {
        #[cfg(test)]
        {
            let attempt = self.reader_attempt.fetch_add(1, Ordering::AcqRel) + 1;
            if self.fail_reader_at.load(Ordering::Acquire) == attempt {
                return Err(io::Error::other("fixture output reader creation failure"));
            }
        }
        thread::Builder::new().spawn(move || read_pipe(pipe))
    }
    pub(super) fn run_at(
        &self,
        program: &Path,
        args: &[std::ffi::OsString],
        timeout: Duration,
        text: bool,
    ) -> Result<String, String> {
        let mut completion = ProcessGroupCompletion::confirmed();
        let result = self.run_at_cancellable(program, args, timeout, text, None, &mut completion);
        completion.wait(Some(&self.stopping));
        result
    }

    pub(super) fn run_at_cancellable(
        &self,
        program: &Path,
        args: &[std::ffi::OsString],
        timeout: Duration,
        text: bool,
        cancellation: Option<&AtomicBool>,
        completion: &mut ProcessGroupCompletion,
    ) -> Result<String, String> {
        if self.stopping.load(Ordering::Acquire)
            || cancellation.is_some_and(|token| token.load(Ordering::Acquire))
        {
            return Err("Ludusavi operation cancelled".to_owned());
        }
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.env("LD_LIBRARY_PATH", "");
        if env::var_os("XDG_RUNTIME_DIR").is_none() {
            let uid = unsafe { libc::getuid() };
            let candidate = format!("/run/user/{uid}");
            command.env(
                "XDG_RUNTIME_DIR",
                if Path::new(&candidate).is_dir() {
                    candidate
                } else {
                    "/run/user/1000".to_owned()
                },
            );
        }
        command.process_group(0);
        let mut child = command
            .spawn()
            .map_err(|error| format!("Could not start Ludusavi command: {error}"))?;
        let pid = match i32::try_from(child.id()) {
            Ok(pid) => pid,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Ludusavi process ID is out of range".to_owned());
            }
        };
        completion.track(pid, Arc::clone(&self.groups), child);
        lock(&self.groups).insert(pid);
        #[cfg(test)]
        if let Some(hook) = lock(&self.after_track_hook).take() {
            hook(pid);
        }
        if self.stopping.load(Ordering::Acquire)
            || cancellation.is_some_and(|token| token.load(Ordering::Acquire))
        {
            let _ = signal_group(pid, libc::SIGTERM);
        }
        let stdout = completion.child_mut().stdout.take().expect("piped stdout");
        let stderr = completion.child_mut().stderr.take().expect("piped stderr");
        let stdout_reader = match self.spawn_output_reader(stdout) {
            Ok(reader) => reader,
            Err(error) => {
                if terminate_group(pid, completion.child_mut()) {
                    completion.confirm_exit();
                    completion.wait(None);
                }
                return Err(format!("Could not start Ludusavi stdout reader: {error}"));
            }
        };
        completion.set_stdout_reader(stdout_reader);
        let stderr_reader = match self.spawn_output_reader(stderr) {
            Ok(reader) => reader,
            Err(error) => {
                if terminate_group(pid, completion.child_mut()) {
                    completion.confirm_exit();
                    completion.wait(None);
                }
                return Err(format!("Could not start Ludusavi stderr reader: {error}"));
            }
        };
        completion.set_stderr_reader(stderr_reader);
        let started = Instant::now();
        let mut status = None;
        let mut outcome = None;
        loop {
            if self.stopping.load(Ordering::Acquire)
                || cancellation.is_some_and(|token| token.load(Ordering::Acquire))
            {
                outcome = Some("cancelled".to_owned());
                break;
            }
            if status.is_none() {
                match completion.child_mut().try_wait() {
                    Ok(Some(child_status)) => {
                        status = Some(child_status);
                        completion.close_pidfd();
                        if !group_exists(pid) {
                            break;
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        outcome = Some(format!("Could not wait for Ludusavi: {error}"));
                        break;
                    }
                }
            } else if !group_exists(pid) {
                break;
            }
            let elapsed = started.elapsed();
            if elapsed >= timeout {
                outcome = Some(format!("timeout:{timeout:?}"));
                break;
            }
            let slice = Duration::from_millis(10).min(timeout - elapsed);
            if status.is_none()
                && let Some(pidfd) = completion.pidfd()
            {
                pidfd.wait_readable(slice);
            } else {
                thread::sleep(slice);
            }
        }
        let group_exited = if outcome.is_some() || group_exists(pid) {
            terminate_group(pid, completion.child_mut())
        } else {
            true
        };
        if !group_exited {
            return Err("Could not confirm Ludusavi process group exit".to_owned());
        }
        if status.is_none() {
            status = completion.child_mut().wait().ok();
        }
        completion.confirm_exit();
        let stdout = match completion
            .take_stdout_reader()
            .ok_or_else(|| "Ludusavi stdout reader was not started".to_owned())?
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("stdout reader panicked")))
        {
            Ok(stdout) => stdout,
            Err(error) => return Err(format!("Could not read Ludusavi stdout: {error}")),
        };
        let stderr = match completion
            .take_stderr_reader()
            .ok_or_else(|| "Ludusavi stderr reader was not started".to_owned())?
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("stderr reader panicked")))
        {
            Ok(stderr) => stderr,
            Err(error) => return Err(format!("Could not read Ludusavi stderr: {error}")),
        };
        if let Some(outcome) = outcome {
            if outcome == "cancelled" {
                Err("Ludusavi operation cancelled".to_owned())
            } else if let Some(timeout) = outcome.strip_prefix("timeout:") {
                Err(format!(
                    "Ludusavi command exceeded its configured timeout after {timeout}: {}",
                    args.join(std::ffi::OsStr::new(" ")).to_string_lossy()
                ))
            } else {
                Err(outcome)
            }
        } else if let Some(status) = status {
            if !status.success() {
                Err(ludusavi_error_message(&stdout).unwrap_or_else(|| {
                    format!(
                        "Ludusavi command failed with exit code {}: {}",
                        status.code().unwrap_or(-1),
                        String::from_utf8_lossy(&stderr).trim()
                    )
                }))
            } else if text {
                Ok(String::from_utf8_lossy(&stdout).into_owned())
            } else {
                String::from_utf8(stdout)
                    .map_err(|error| format!("Ludusavi output is not UTF-8: {error}"))
            }
        } else {
            Err("Could not reap Ludusavi child process".to_owned())
        }
    }

    pub(super) fn cancel_all(&self) {
        self.stopping.store(true, Ordering::Release);
        for pid in lock(&self.groups).iter().copied() {
            let _ = signal_group(pid, libc::SIGTERM);
        }
    }
    pub(super) fn groups_exited(&self) -> bool {
        let mut groups = lock(&self.groups);
        groups.retain(|pid| group_exists(*pid));
        groups.is_empty()
    }
}

fn read_pipe(mut pipe: impl Read) -> io::Result<Vec<u8>> {
    let mut output = Vec::new();
    pipe.read_to_end(&mut output)?;
    Ok(output)
}

fn terminate_group(pid: i32, child: &mut Child) -> bool {
    let _ = signal_group(pid, libc::SIGTERM);
    let grace_end = Instant::now() + TERMINATE_GRACE;
    while Instant::now() < grace_end && group_exists(pid) {
        let _ = child.try_wait();
        thread::sleep(Duration::from_millis(10));
    }
    if group_exists(pid) {
        let _ = signal_group(pid, libc::SIGKILL);
    }
    let deadline = Instant::now() + KILL_CONFIRM_TIMEOUT;
    while group_exists(pid) && Instant::now() < deadline {
        let _ = child.try_wait();
        thread::sleep(Duration::from_millis(10));
    }
    if child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    !group_exists(pid)
}
fn signal_group(pid: i32, signal: i32) -> bool {
    if pid <= 1 {
        return false;
    }
    unsafe { libc::kill(-pid, signal) == 0 }
}

fn group_exists(pid: i32) -> bool {
    if pid <= 1 {
        return false;
    }
    if unsafe { libc::kill(-pid, 0) } == 0 {
        true
    } else {
        io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timeout_kills_and_confirms_the_entire_process_group() {
        let directory = tempfile::tempdir().unwrap();
        let pid_file = directory.path().join("process-group");
        let args = [
            "-c".into(),
            "trap '' TERM; sleep 30 & echo $$ > \"$1\"; wait".into(),
            "sh".into(),
            pid_file.as_os_str().to_owned(),
        ];
        let processes = ProcessManager::default();
        let error = processes
            .run_at(Path::new("/bin/sh"), &args, Duration::from_millis(80), true)
            .unwrap_err();
        assert!(error.contains("timeout"), "{error}");
        let process_group = std::fs::read_to_string(pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(!group_exists(process_group));
        assert!(processes.groups_exited());
    }
    #[test]
    fn output_reader_creation_failure_terminates_the_owned_process_group() {
        for failure_index in [1, 2] {
            let args = [
                "-c".into(),
                "trap '' TERM; sleep 30 & wait".into(),
                "sh".into(),
            ];
            let processes = ProcessManager::default();
            processes
                .fail_reader_at
                .store(failure_index, std::sync::atomic::Ordering::Release);
            let mut completion = super::ProcessGroupCompletion::confirmed();
            let error = processes
                .run_at_cancellable(
                    Path::new("/bin/sh"),
                    &args,
                    Duration::from_secs(2),
                    true,
                    None,
                    &mut completion,
                )
                .unwrap_err();
            completion.wait(None);
            let process_group = completion.pid.unwrap();
            assert!(completion.confirmed);
            assert!(!group_exists(process_group));
            assert!(processes.groups_exited());
            assert!(
                error.contains("reader"),
                "failure at reader {failure_index} returned {error}"
            );
        }
    }
    #[test]
    fn successful_leader_waits_for_writer_descendant_before_returning() {
        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join("writer-finished");
        let args = [
            "-c".into(),
            "printf '{}\\n'; (sleep 0.1; printf child-finished > \"$1\") &".into(),
            "sh".into(),
            marker.as_os_str().to_owned(),
        ];
        let processes = ProcessManager::default();
        let output = processes
            .run_at(Path::new("/bin/sh"), &args, Duration::from_secs(1), true)
            .unwrap();
        assert_eq!(output, "{}\n");
        assert!(
            marker.exists(),
            "writer descendant was terminated before finishing"
        );
        assert_eq!(std::fs::read_to_string(marker).unwrap(), "child-finished");
        assert!(processes.groups_exited());
    }
    fn run_script(script: &str, argument: &str) -> Result<String, String> {
        let args = ["-c".into(), script.into(), "sh".into(), argument.into()];
        ProcessManager::default().run_at(Path::new("/bin/sh"), &args, Duration::from_secs(2), true)
    }
    #[test]
    fn failed_command_reports_ludusavi_item_error_message() {
        let json = r#"{"errors":{"someGamesFailed":true},"overall":{},"games":{"Brotato":{"decision":"Processed","change":"New","files":{"/path/save":{"failed":true,"error":{"message":"Error: This game's backup history file is missing"}}},"registry":{}}}}"#;
        let error = run_script(
            "printf '%s\\n' \"$1\"; printf 'stderr text\\n' >&2; exit 1",
            json,
        )
        .unwrap_err();
        assert_eq!(error, "Error: This game's backup history file is missing");
    }
    #[test]
    fn failed_command_without_usable_item_message_keeps_stderr_error() {
        let expected = "Ludusavi command failed with exit code 1: stderr text";
        let cases = [
            "not json",
            r#"{"games":{"Brotato":{"files":{"/path/save":{"failed":false}}}}}"#,
            r#"{"games":{"Brotato":{"files":{"/path/save":{"failed":true}}}}}"#,
            r#"{"games":{"Brotato":{"files":{"/path/save":{"failed":true,"error":{"message":""}}}}}}"#,
        ];
        for json in cases {
            let error = run_script(
                "printf '%s\\n' \"$1\"; printf 'stderr text\\n' >&2; exit 1",
                json,
            )
            .unwrap_err();
            assert_eq!(error, expected, "{json}");
        }
    }
    #[test]
    fn failed_command_reports_ludusavi_registry_item_error_message() {
        let json = r#"{"games":{"Brotato":{"files":{},"registry":{"HKEY_CURRENT_USER\\Software\\Game":{"failed":true,"error":{"message":"Registry save denied"}}}}}}"#;
        let error = run_script(
            "printf '%s\\n' \"$1\"; printf 'stderr text\\n' >&2; exit 1",
            json,
        )
        .unwrap_err();
        assert_eq!(error, "Registry save denied");
    }
    #[test]
    fn failed_command_skips_failed_items_without_usable_message() {
        for json in [
            r#"{"games":{"First":{"files":{"/a":{"failed":true,"error":{"message":""}}}},"Second":{"files":{"/b":{"failed":true,"error":{"message":"Save denied"}}}}}}"#,
            r#"{"games":{"Game":{"files":{"/a":{"failed":true},"/b":{"failed":true,"error":{"message":"Save denied"}}}}}}"#,
        ] {
            let error = run_script(
                "printf '%s\\n' \"$1\"; printf 'stderr text\\n' >&2; exit 1",
                json,
            )
            .unwrap_err();
            assert_eq!(error, "Save denied", "{json}");
        }
    }
    #[test]
    fn successful_command_returns_stdout_even_with_failed_item() {
        let json = r#"{"games":{"Brotato":{"files":{"/path/save":{"failed":true,"error":{"message":"Ignored"}}}}}}"#;
        let output = run_script("printf '%s\\n' \"$1\"", json).unwrap();
        assert_eq!(output, format!("{json}\n"));
    }

    #[test]
    fn prompt_exit_wakeup_beats_ten_millisecond_polling() {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

        let probe_available =
            unsafe { libc::syscall(libc::SYS_pidfd_open, 1 as libc::pid_t, 0 as libc::c_uint) };
        if probe_available >= 0 {
            unsafe { libc::close(probe_available as RawFd) };
        } else if io::Error::last_os_error().raw_os_error() == Some(libc::ENOSYS) {
            return;
        }

        let processes = ProcessManager::default();
        let args = ["-c".into(), "sleep 0.002".into()];
        let mut gaps = Vec::with_capacity(20);
        for _ in 0..20 {
            let observer = Arc::new(Mutex::new(None::<thread::JoinHandle<Option<Instant>>>));
            let observer_hook = Arc::clone(&observer);
            *lock(&processes.after_track_hook) = Some(Box::new(move |pid| {
                let raw = unsafe {
                    libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0 as libc::c_uint)
                };
                if raw >= 0 {
                    let fd = unsafe { OwnedFd::from_raw_fd(raw as RawFd) };
                    let handle = thread::spawn(move || {
                        let mut pfd = libc::pollfd {
                            fd: fd.as_raw_fd(),
                            events: libc::POLLIN,
                            revents: 0,
                        };
                        loop {
                            let rc = unsafe { libc::poll(&mut pfd, 1, 5_000) };
                            if rc < 0
                                && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR)
                            {
                                continue;
                            }
                            return (rc > 0).then(Instant::now);
                        }
                    });
                    *lock(&observer_hook) = Some(handle);
                }
            }));
            processes
                .run_at(Path::new("/bin/sh"), &args, Duration::from_secs(2), true)
                .unwrap();
            let returned_at = Instant::now();
            let exit_ready_at = lock(&observer)
                .take()
                .and_then(|handle| handle.join().ok().flatten())
                .expect("test pidfd observer recorded exit");
            gaps.push(returned_at.saturating_duration_since(exit_ready_at));
        }
        let total_ns: u128 = gaps.iter().map(Duration::as_nanos).sum();
        let mean = Duration::from_nanos((total_ns / gaps.len() as u128) as u64);
        let max = gaps.iter().copied().max().unwrap_or_default();
        eprintln!(
            "pidfd wakeup gap over {} runs: mean={:.3}ms max={:.3}ms",
            gaps.len(),
            mean.as_secs_f64() * 1000.0,
            max.as_secs_f64() * 1000.0
        );
        assert!(
            mean < Duration::from_millis(2),
            "expected mean wakeup gap < 2ms, got {mean:?} (max {max:?})"
        );
    }

    #[test]
    fn descendant_wait_does_not_busy_spin_after_leader_exit() {
        fn thread_cpu_time() -> Duration {
            let mut usage = unsafe { std::mem::zeroed::<libc::rusage>() };
            assert_eq!(
                unsafe { libc::getrusage(libc::RUSAGE_THREAD, &mut usage) },
                0
            );
            let secs = u64::try_from(usage.ru_utime.tv_sec + usage.ru_stime.tv_sec).unwrap_or(0);
            let usecs = u32::try_from(usage.ru_utime.tv_usec + usage.ru_stime.tv_usec).unwrap_or(0);
            Duration::from_secs(secs) + Duration::from_micros(u64::from(usecs))
        }

        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join("writer-finished");
        let args = [
            "-c".into(),
            "printf '{}\\n'; (sleep 0.12; printf done > \"$1\") &".into(),
            "sh".into(),
            marker.as_os_str().to_owned(),
        ];
        let processes = ProcessManager::default();
        let cpu_before = thread_cpu_time();
        let output = processes
            .run_at(Path::new("/bin/sh"), &args, Duration::from_secs(2), true)
            .unwrap();
        let cpu_used = thread_cpu_time().saturating_sub(cpu_before);
        assert_eq!(output, "{}\n");
        assert_eq!(std::fs::read_to_string(marker).unwrap(), "done");
        assert!(
            cpu_used < Duration::from_millis(40),
            "waiting for descendant consumed too much thread CPU: {cpu_used:?}"
        );
    }

    #[test]
    fn process_wait_closes_pidfd_on_all_exit_paths() {
        let processes = ProcessManager::default();
        let mut completion = super::ProcessGroupCompletion::confirmed();
        processes
            .run_at_cancellable(
                Path::new("/bin/true"),
                &[],
                Duration::from_secs(1),
                true,
                None,
                &mut completion,
            )
            .unwrap();
        assert!(completion.pidfd().is_none());

        let mut completion = super::ProcessGroupCompletion::confirmed();
        assert!(
            processes
                .run_at_cancellable(
                    Path::new("/bin/false"),
                    &[],
                    Duration::from_secs(1),
                    true,
                    None,
                    &mut completion,
                )
                .is_err()
        );
        assert!(completion.pidfd().is_none());

        let mut completion = super::ProcessGroupCompletion::confirmed();
        let timeout_err = processes
            .run_at_cancellable(
                Path::new("/bin/sh"),
                &["-c".into(), "sleep 5".into()],
                Duration::from_millis(30),
                true,
                None,
                &mut completion,
            )
            .unwrap_err();
        assert!(timeout_err.contains("timeout"), "{timeout_err}");
        assert!(completion.pidfd().is_none());

        let cancel = AtomicBool::new(false);
        *lock(&processes.after_track_hook) = Some(Box::new({
            let cancel = &cancel as *const AtomicBool as usize;
            move |_pid| {
                // SAFETY: `cancel` lives on this stack frame until after `run_at_cancellable` returns.
                unsafe { &*(cancel as *const AtomicBool) }.store(true, Ordering::Release);
            }
        }));
        let mut completion = super::ProcessGroupCompletion::confirmed();
        let cancel_err = processes
            .run_at_cancellable(
                Path::new("/bin/sh"),
                &["-c".into(), "sleep 5".into()],
                Duration::from_secs(2),
                true,
                Some(&cancel),
                &mut completion,
            )
            .unwrap_err();
        assert_eq!(cancel_err, "Ludusavi operation cancelled");
        assert!(completion.pidfd().is_none());
        assert!(processes.groups_exited());
    }
}
