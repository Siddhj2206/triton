//! Deterministic setup data for standalone previews.
use crate::mercury::{DiskInfo, InstallEvent, PartitionInfo, SystemCapabilities};
pub fn mock_disks() -> Vec<DiskInfo> {
    let disk =
        |name: &str, model: &str, serial: &str, size_bytes, transport: &str, partitions| DiskInfo {
            path: format!("/dev/{name}"),
            name: name.into(),
            model: model.into(),
            serial: serial.into(),
            size_bytes,
            removable: false,
            transport: transport.into(),
            rotational: false,
            partitions,
        };
    vec![
        disk(
            "nvme0n1",
            "Samsung SSD 990 PRO 1TB",
            "S7K0NX0W1",
            1_000_204_886_016,
            "nvme",
            vec![
                PartitionInfo {
                    path: "/dev/nvme0n1p1".into(),
                    size_bytes: 272_629_760,
                    fstype: Some("vfat".into()),
                    label: Some("SYSTEM".into()),
                },
                PartitionInfo {
                    path: "/dev/nvme0n1p2".into(),
                    size_bytes: 999_932_256_256,
                    fstype: Some("ntfs".into()),
                    label: Some("Windows".into()),
                },
            ],
        ),
        disk(
            "nvme1n1",
            "WD PC SN740 512GB",
            "WD512SN740",
            512_110_190_592,
            "nvme",
            vec![],
        ),
        disk(
            "sda",
            "Crucial MX500 2TB",
            "CT2MX500",
            2_000_398_934_016,
            "sata",
            vec![],
        ),
    ]
}

pub fn mock_capabilities() -> SystemCapabilities {
    SystemCapabilities {
        has_tpm2: true,
        has_luks_root: true,
        is_uefi: true,
        secure_boot_enabled: false,
    }
}

pub fn mock_install_stages() -> Vec<InstallEvent> {
    [
        (
            "validate",
            5,
            "Checking the target disk and installation tools",
        ),
        ("partition", 15, "Partitioning /dev/nvme1n1"),
        ("encrypt", 25, "Setting up LUKS2 encryption"),
        ("format", 35, "Formatting the EFI and root filesystems"),
        ("mount", 45, "Mounting the target filesystems"),
        ("install", 50, "Installing the Mercury image"),
        ("configure", 88, "Applying settings to the installed system"),
        (
            "finalize",
            95,
            "Syncing and unmounting the installed system",
        ),
        ("finalize", 100, "Installation complete"),
    ]
    .into_iter()
    .map(|(stage, percent, message)| InstallEvent::Stage {
        stage: stage.into(),
        percent,
        message: message.into(),
    })
    .chain([InstallEvent::Complete {
        disk: "/dev/nvme1n1".into(),
        encrypted: true,
        wifi_profiles_copied: 1,
    }])
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mock_disks_offer_existing_windows_and_blank_install_targets() {
        let disks = mock_disks();
        assert_eq!(disks.len(), 3);
        assert_eq!(disks[0].transport, "nvme");
        assert!(
            disks[0]
                .partitions
                .iter()
                .any(|part| part.fstype.as_deref() == Some("vfat"))
        );
        assert!(
            disks[0]
                .partitions
                .iter()
                .any(|part| part.fstype.as_deref() == Some("ntfs"))
        );
        assert_eq!(disks[1].transport, "nvme");
        assert!(disks[1].partitions.is_empty());
        assert_eq!(disks[2].transport, "sata");
        assert!(!disks[2].rotational);
        assert!(disks[2].size_bytes > disks[0].size_bytes);
    }

    #[test]
    fn mock_capabilities_allow_optional_enrollment() {
        assert_eq!(
            mock_capabilities(),
            SystemCapabilities {
                has_tpm2: true,
                has_luks_root: true,
                is_uefi: true,
                secure_boot_enabled: false,
            }
        );
    }

    #[test]
    fn mock_install_progress_increases_until_completion() {
        let events = mock_install_stages();
        let (last, stages) = events.split_last().expect("installation events");
        let progress: Vec<_> = stages
            .iter()
            .map(|event| match event {
                InstallEvent::Stage { percent, .. } => *percent,
                _ => panic!("expected a progress stage"),
            })
            .collect();
        assert_eq!(progress.first(), Some(&5));
        assert_eq!(progress.last(), Some(&100));
        assert!(progress.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(
            last,
            &InstallEvent::Complete {
                disk: mock_disks()[1].path.clone(),
                encrypted: true,
                wifi_profiles_copied: 1,
            }
        );
    }
}
