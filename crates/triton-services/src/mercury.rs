//! Client for Mercury's privileged live installer and first-boot helpers.

use std::path::Path;
use std::process::Stdio;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::{Child, Command};

use crate::Secret;

const INSTALL: &str = "/usr/libexec/mercury/mercury-install";
const OOBE_FINISH: &str = "/usr/libexec/mercury/mercury-oobe-finish";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PartitionInfo {
    pub path: String,
    pub size_bytes: u64,
    pub fstype: Option<String>,
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DiskInfo {
    pub path: String,
    pub name: String,
    pub model: String,
    pub serial: String,
    pub size_bytes: u64,
    pub removable: bool,
    pub transport: String,
    pub rotational: bool,
    pub partitions: Vec<PartitionInfo>,
}

#[derive(Debug, Clone)]
pub struct InstallRequest {
    pub disk: String,
    pub hostname: Option<String>,
    pub encrypt: bool,
    pub passphrase: Option<Secret>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum InstallEvent {
    Stage {
        stage: String,
        percent: u8,
        message: String,
    },
    Complete {
        disk: String,
        encrypted: bool,
        wifi_profiles_copied: usize,
    },
    Error {
        stage: String,
        message: String,
    },
}

#[derive(Debug, Clone)]
pub struct OobeFinishRequest {
    pub enroll_tpm2: bool,
    pub tpm2_pcrs: Option<String>,
    pub luks_passphrase: Option<Secret>,
    pub enroll_secure_boot: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OobeFinishResult {
    pub marker: String,
    pub tpm2_enrolled_devices: Vec<String>,
    pub secure_boot_enrolled: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemCapabilities {
    pub has_tpm2: bool,
    pub has_luks_root: bool,
    pub is_uefi: bool,
    pub secure_boot_enabled: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum DiskReply {
    Listed { disks: Vec<DiskInfo> },
    Failed { event: DiskError, message: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum DiskError {
    Error,
}

pub fn parse_disks_json(json: &str) -> Result<Vec<DiskInfo>, String> {
    match serde_json::from_str(json).map_err(json_error)? {
        DiskReply::Listed { disks } => Ok(disks),
        DiskReply::Failed {
            event: DiskError::Error,
            message,
        } => Err(message),
    }
}

pub fn parse_install_event(line: &str) -> Result<InstallEvent, String> {
    serde_json::from_str(line).map_err(json_error)
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum OobeReply {
    Complete(OobeFinishResult),
    Error { message: String },
}

pub fn parse_oobe_finish_json(json: &str) -> Result<OobeFinishResult, String> {
    match serde_json::from_str(json).map_err(json_error)? {
        OobeReply::Complete(result) => Ok(result),
        OobeReply::Error { message } => Err(message),
    }
}

fn json_error(err: serde_json::Error) -> String {
    format!("invalid Mercury helper response: {err}")
}

fn privileged(program: &str) -> Command {
    let mut cmd = if rustix::process::geteuid().is_root() {
        Command::new(program)
    } else {
        let mut cmd = Command::new("pkexec");
        cmd.arg(program);
        cmd
    };
    cmd.env("LC_ALL", "C");
    cmd
}

pub async fn list_disks() -> Result<Vec<DiskInfo>, String> {
    let output = privileged(INSTALL)
        .args(["list-disks", "--json"])
        .output()
        .await
        .map_err(|err| format!("could not list installation disks: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let disks = parse_disks_json(&stdout);
    if output.status.success() {
        disks
    } else if let Err(message) = disks
        && !stdout.trim().is_empty()
    {
        Err(message)
    } else {
        Err(failed("disk listing", &output))
    }
}

fn failed(operation: &str, output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.trim().is_empty() {
        format!("Mercury {operation} failed ({})", output.status)
    } else {
        format!("Mercury {operation} failed: {}", stderr.trim())
    }
}

fn passphrase_input(cmd: &mut Command, passphrase: Option<&Secret>) -> Result<(), String> {
    let Some(passphrase) = passphrase else {
        cmd.stdin(Stdio::null());
        return Ok(());
    };
    if passphrase.expose().is_empty() || passphrase.expose().ends_with('\r') {
        return Err("passphrase must be nonempty and cannot end with a carriage return".into());
    }
    cmd.args(["--passphrase-fd", "0"]).stdin(Stdio::piped());
    Ok(())
}

async fn write_passphrase(child: &mut Child, passphrase: Option<&Secret>) -> Result<(), String> {
    if let Some(passphrase) = passphrase {
        let mut stdin = child
            .stdin
            .take()
            .ok_or("Mercury passphrase input unavailable")?;
        stdin
            .write_all(passphrase.expose().as_bytes())
            .await
            .map_err(|err| format!("could not send Mercury passphrase: {err}"))?;
        stdin
            .write_all(b"\n")
            .await
            .map_err(|err| format!("could not finish sending Mercury passphrase: {err}"))?;
    }
    Ok(())
}

pub async fn run_install(
    req: InstallRequest,
    mut on_event: impl FnMut(InstallEvent) + Send,
) -> Result<(), String> {
    let mut cmd = privileged(INSTALL);
    cmd.args(["run", "--json", "--disk", &req.disk])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(hostname) = &req.hostname {
        cmd.arg("--hostname").arg(hostname);
    }
    let passphrase = if req.encrypt {
        cmd.arg("--encrypt");
        Some(
            req.passphrase
                .as_ref()
                .ok_or("encryption requires a passphrase")?,
        )
    } else {
        None
    };
    passphrase_input(&mut cmd, passphrase)?;

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("could not start Mercury installer: {err}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or("Mercury installer output unavailable")?;
    let stderr_task = child.stderr.take().map(|mut stderr| {
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt as _;
            let mut buf = Vec::new();
            let _ = stderr.read_to_end(&mut buf).await;
            String::from_utf8_lossy(&buf).trim().to_owned()
        })
    });
    let mut lines = BufReader::new(stdout).lines();
    let input_error = write_passphrase(&mut child, passphrase).await.err();
    let mut helper_error = None;
    let mut protocol_error = None;
    let mut complete = false;
    loop {
        let line = match lines.next_line().await {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(err) => {
                protocol_error = Some(format!("could not read Mercury installer output: {err}"));
                drop(lines);
                break;
            }
        };
        match parse_install_event(&line) {
            Ok(event) => {
                match &event {
                    InstallEvent::Complete { .. } => complete = true,
                    InstallEvent::Error { stage, message } => {
                        helper_error = Some(format!("{stage}: {message}"));
                    }
                    InstallEvent::Stage { .. } => {}
                }
                on_event(event);
            }
            Err(err) => {
                protocol_error.get_or_insert(err);
            }
        }
    }
    let status = child
        .wait()
        .await
        .map_err(|err| format!("could not wait for Mercury installer: {err}"))?;
    let stderr = match stderr_task {
        Some(task) => task.await.unwrap_or_default(),
        None => String::new(),
    };
    if let Some(err) = helper_error.or(input_error).or(protocol_error) {
        Err(err)
    } else if !status.success() {
        if stderr.is_empty() {
            Err(format!("Mercury installer failed ({status})"))
        } else {
            Err(format!("Mercury installer failed: {stderr}"))
        }
    } else if !complete {
        Err("Mercury installer exited without a completion event".into())
    } else {
        Ok(())
    }
}

pub async fn finish_oobe(req: OobeFinishRequest) -> Result<OobeFinishResult, String> {
    let mut cmd = privileged(OOBE_FINISH);
    cmd.arg("--json")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let passphrase = if req.enroll_tpm2 {
        cmd.arg("--enroll-tpm2");
        if let Some(pcrs) = &req.tpm2_pcrs {
            cmd.arg("--tpm2-pcrs").arg(pcrs);
        }
        req.luks_passphrase.as_ref()
    } else {
        None
    };
    if req.enroll_secure_boot {
        cmd.arg("--enroll-secure-boot");
    }
    passphrase_input(&mut cmd, passphrase)?;
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("could not start Mercury first-boot helper: {err}"))?;
    let input_error = write_passphrase(&mut child, passphrase).await.err();
    let output = child
        .wait_with_output()
        .await
        .map_err(|err| format!("could not wait for Mercury first-boot helper: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let result = parse_oobe_finish_json(&stdout);
    if let Err(message) = &result
        && !stdout.trim().is_empty()
    {
        return Err(message.clone());
    }
    if let Some(err) = input_error {
        return Err(err);
    }
    if output.status.success() {
        result
    } else {
        Err(failed("first-boot setup", &output))
    }
}

pub async fn probe_capabilities() -> SystemCapabilities {
    let (luks, secure_boot) = tokio::join!(
        Command::new("lsblk")
            .args(["-nrpo", "FSTYPE"])
            .env("LC_ALL", "C")
            .output(),
        Command::new("mokutil")
            .arg("--sb-state")
            .env("LC_ALL", "C")
            .output(),
    );
    let reports = |output: std::io::Result<std::process::Output>, value: &str| {
        output.is_ok_and(|output| {
            output.status.success()
                && String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .any(|line| line.trim() == value)
        })
    };
    SystemCapabilities {
        has_tpm2: Path::new("/dev/tpmrm0").exists(),
        has_luks_root: reports(luks, "crypto_LUKS"),
        is_uefi: Path::new("/sys/firmware/efi").is_dir(),
        secure_boot_enabled: reports(secure_boot, "SecureBoot enabled"),
    }
}

/// Run [`list_disks`] on a temporary single-threaded Tokio runtime.
pub fn list_disks_blocking() -> Result<Vec<DiskInfo>, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start async runtime: {err}"))?;
    rt.block_on(list_disks())
}

/// Run [`run_install`] on a temporary single-threaded Tokio runtime.
pub fn run_install_blocking(
    req: InstallRequest,
    on_event: impl FnMut(InstallEvent) + Send,
) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start async runtime: {err}"))?;
    rt.block_on(run_install(req, on_event))
}

/// Run [`finish_oobe`] on a temporary single-threaded Tokio runtime.
pub fn finish_oobe_blocking(req: OobeFinishRequest) -> Result<OobeFinishResult, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start async runtime: {err}"))?;
    rt.block_on(finish_oobe(req))
}

/// Run [`probe_capabilities`] on a temporary single-threaded Tokio runtime.
pub fn probe_capabilities_blocking() -> SystemCapabilities {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return SystemCapabilities::default();
    };
    rt.block_on(probe_capabilities())
}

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
    fn parses_disk_envelope_and_nullable_partition_metadata() {
        let disks = parse_disks_json(r#"{"disks":[{
            "path":"/dev/nvme0n1","name":"nvme0n1","model":"NVMe SSD","serial":"",
            "size_bytes":1000204886016,"removable":false,"transport":"nvme","rotational":false,
            "partitions":[{"path":"/dev/nvme0n1p1","size_bytes":272629760,"fstype":"vfat","label":null}]
        }]}"#).expect("disk response");
        let disk = &disks[0];
        assert_eq!(disk.size_bytes, 1_000_204_886_016);
        assert_eq!(disk.transport, "nvme");
        assert_eq!(
            disk.partitions,
            [PartitionInfo {
                path: "/dev/nvme0n1p1".into(),
                size_bytes: 272_629_760,
                fstype: Some("vfat".into()),
                label: None,
            }]
        );
        assert_eq!(parse_disks_json(r#"{"disks":[]}"#), Ok(vec![]));
        assert_eq!(
            parse_disks_json(r#"{"event":"error","stage":"list-disks","message":"lsblk failed"}"#),
            Err("lsblk failed".into()),
        );
        assert!(parse_disks_json("[]").is_err());
        assert!(parse_disks_json(r#"{"disks":[{"path":"/dev/sda"}]}"#).is_err());
    }

    #[test]
    fn parses_all_three_install_events() {
        assert_eq!(
            parse_install_event(
                r#"{"event":"stage","stage":"install","percent":50,"message":"Installing"}"#
            ),
            Ok(InstallEvent::Stage {
                stage: "install".into(),
                percent: 50,
                message: "Installing".into()
            }),
        );
        assert_eq!(
            parse_install_event(
                r#"{"event":"complete","percent":100,"disk":"/dev/vda","encrypted":false,
                "esp_part":"/dev/vda1","root_part":"/dev/vda2","luks_uuid":null,"root_uuid":"test",
                "target_imgref":"registry.example/mercury:latest","wifi_profiles_copied":2}"#
            ),
            Ok(InstallEvent::Complete {
                disk: "/dev/vda".into(),
                encrypted: false,
                wifi_profiles_copied: 2
            }),
        );
        assert_eq!(
            parse_install_event(
                r#"{"event":"error","stage":"partition","message":"disk is in use"}"#
            ),
            Ok(InstallEvent::Error {
                stage: "partition".into(),
                message: "disk is in use".into()
            }),
        );
        assert!(parse_install_event(r#"{"event":"unexpected"}"#).is_err());
        assert!(
            parse_install_event(
                r#"{"event":"stage","stage":"install","percent":256,"message":"too high"}"#
            )
            .is_err()
        );
        assert!(parse_install_event("not JSON").is_err());
    }

    #[test]
    fn parses_oobe_success_and_error_responses() {
        assert_eq!(
            parse_oobe_finish_json(
                r#"{"status":"complete","marker":"/var/lib/mercury/oobe-complete",
                "tpm2_enrolled_devices":["/dev/vda2"],"secure_boot_enrolled":true}"#
            ),
            Ok(OobeFinishResult {
                marker: "/var/lib/mercury/oobe-complete".into(),
                tpm2_enrolled_devices: vec!["/dev/vda2".into()],
                secure_boot_enrolled: true,
            }),
        );
        assert_eq!(
            parse_oobe_finish_json(
                r#"{"status":"error","message":"OOBE is not active on this boot"}"#
            ),
            Err("OOBE is not active on this boot".into()),
        );
        assert!(parse_oobe_finish_json(r#"{"status":"complete"}"#).is_err());
        assert!(parse_oobe_finish_json(r#"{"status":"pending","marker":"/somewhere"}"#).is_err());
    }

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
