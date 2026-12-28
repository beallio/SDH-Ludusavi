use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicU64, Ordering},
};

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

#[cfg(test)]
mod tests {
    use super::{MountDiff, MountGeneration, diff_mounts};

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
}
