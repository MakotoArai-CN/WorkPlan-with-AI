use crate::update_install::windows_quote as quote;
use crate::update_install::{Installation, Kind};
use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use windows_sys::{core::{w, PCWSTR}, Win32::System::ApplicationInstallationAndServicing::*};

#[derive(Debug, PartialEq, Eq)]
pub struct MissingMsiCache {
    pub version: String,
    pub product_code: String,
    pub package_code: String,
}

pub struct VerifiedMsiSource {
    pub path: std::path::PathBuf,
    pub size: u64,
    pub digest: String,
}

pub struct LockedMsiSource {
    _file: fs::File,
    source: VerifiedMsiSource,
}

impl Drop for VerifiedMsiSource {
    fn drop(&mut self) {
        if let Some(directory) = self.path.parent() {
            let _ = fs::remove_file(&self.path);
            let _ = fs::remove_dir(directory);
        }
    }
}

pub fn valid_msi_code(code: &str) -> bool {
    code.len() == 38 && code.bytes().enumerate().all(|(index, byte)| match index {
        0 => byte == b'{',
        37 => byte == b'}',
        9 | 14 | 19 | 24 => byte == b'-',
        _ => byte.is_ascii_hexdigit(),
    })
}

fn read_msi_string(get: impl Fn(*mut u16, *mut u32) -> u32) -> Result<String, String> {
    let mut buffer = [0u16; 32768];
    let mut length = buffer.len() as u32;
    let code = get(buffer.as_mut_ptr(), &mut length);
    if code != 0 || length as usize >= buffer.len() {
        return Err(format!("Windows Installer could not read MSI metadata ({code})"));
    }
    String::from_utf16(&buffer[..length as usize]).map_err(|error| error.to_string())
}

pub fn missing_msi_cache(installation: &Installation) -> Result<Option<MissingMsiCache>, String> {
    if installation.kind != Kind::Msi || !installation.machine_wide {
        return Ok(None);
    }
    let product_code = installation.msi_product_code.clone().ok_or("MSI product not identified")?;
    let code: Vec<u16> = product_code.encode_utf16().chain(Some(0)).collect();
    let property = |name: PCWSTR| read_msi_string(|value, length| unsafe {
        MsiGetProductInfoW(code.as_ptr(), name, value, length)
    });
    let local_package = std::path::PathBuf::from(property(INSTALLPROPERTY_LOCALPACKAGE)?);
    if !local_package.is_absolute() {
        return Err("The registered Windows Installer cache location is invalid".into());
    }
    if local_package.try_exists().map_err(|error| error.to_string())? {
        return Ok(None);
    }
    let version = property(INSTALLPROPERTY_VERSIONSTRING)?;
    let package_code = property(INSTALLPROPERTY_PACKAGECODE)?;
    if crate::updates::version_parts(&version).is_none() || !valid_msi_code(&package_code) {
        return Err("The original WorkPlan MSI cannot be uniquely identified".into());
    }
    Ok(Some(MissingMsiCache { version, product_code, package_code }))
}

#[derive(Default)]
struct MsiHandle(MSIHANDLE);

impl Drop for MsiHandle {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { MsiCloseHandle(self.0) };
        }
    }
}

fn msi_identity(path: &Path) -> Result<(String, String), String> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut database = MsiHandle::default();
    let mut view = MsiHandle::default();
    let mut record = MsiHandle::default();
    let mut summary = MsiHandle::default();
    unsafe {
        if MsiOpenDatabaseW(path.as_ptr(), std::ptr::null(), &mut database.0) != 0
            || MsiDatabaseOpenViewW(database.0, w!("SELECT \x60Value\x60 FROM \x60Property\x60 WHERE \x60Property\x60 = 'ProductCode'"), &mut view.0) != 0
            || MsiViewExecute(view.0, 0) != 0
            || MsiViewFetch(view.0, &mut record.0) != 0
            || MsiGetSummaryInformationW(database.0, std::ptr::null(), 0, &mut summary.0) != 0
        {
            return Err("Unable to read the original WorkPlan MSI identity".into());
        }
        let product = read_msi_string(|value, length| MsiRecordGetStringW(record.0, 1, value, length))?;
        let package = read_msi_string(|value, length| MsiSummaryInfoGetPropertyW(
            summary.0, PID_REVNUMBER, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), value, length,
        ))?;
        Ok((product, package))
    }
}

pub fn verify_and_lock_source(source: VerifiedMsiSource, expected: &MissingMsiCache) -> Result<LockedMsiSource, String> {
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ};
    use std::os::windows::fs::MetadataExt;
    let metadata = fs::symlink_metadata(&source.path).map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("Original MSI must be a regular file".into());
    }
    let mut file = fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ)
        .open(&source.path).map_err(|error| error.to_string())?;
    if file.metadata().map_err(|error| error.to_string())?.len() != source.size {
        return Err("Original MSI size has changed".into());
    }
    let mut digest = Sha256::new();
    std::io::copy(&mut file, &mut digest).map_err(|error| error.to_string())?;
    if format!("{:x}", digest.finalize()) != source.digest {
        return Err("Original MSI SHA-256 verification failed".into());
    }
    let (product, package) = msi_identity(&source.path)?;
    if !product.eq_ignore_ascii_case(&expected.product_code) || !package.eq_ignore_ascii_case(&expected.package_code) {
        return Err("The official MSI does not match this installation's original package".into());
    }
    Ok(LockedMsiSource { _file: file, source })
}

// ProcessStartInfo receives a Windows command-line string, never script source.
fn arguments(installation: &Installation, package: &Path) -> String {
    if installation.kind == Kind::Msi {
        format!(
            "/i {} /passive /norestart REBOOT=ReallySuppress INSTALLDIR={}",
            quote(&package.to_string_lossy()),
            quote(&installation.directory.to_string_lossy())
        )
    } else {
        // NSIS /D must be last, and must not be quoted (even with spaces).
        // /S also skips the language selector; /P alone can still show it.
        format!("/S /UPDATE /D={}", installation.directory.to_string_lossy())
    }
}

pub fn start(
    installation: &Installation,
    package: &Path,
    size: u64,
    digest: &str,
    id: &str,
    version: &str,
    directory: &Path,
    recovery: Option<LockedMsiSource>,
) -> Result<(Value, std::path::PathBuf), String> {
    use std::os::windows::process::CommandExt;
    if !matches!(installation.kind, Kind::Nsis | Kind::Msi)
        || (installation.kind == Kind::Nsis && installation.machine_wide)
        || (installation.kind == Kind::Msi && !installation.machine_wide)
    {
        return Err("Unsupported installer scope; use the manual installer".into());
    }
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let status = directory.join("last-install.json");
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let nonce: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
    let acknowledgement = directory.join(format!("handoff-{nonce}.ok"));
    let system = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .ok_or("Cannot locate Windows")?;
    let program = if installation.kind == Kind::Msi {
        system.join("System32/msiexec.exe")
    } else {
        package.to_path_buf()
    };
    let repair = recovery.as_ref().map(|locked| &locked.source).map(|source| json!({
        "package": source.path, "size": source.size, "digest": source.digest,
        "arguments": format!("/fv {} /passive /norestart REBOOT=ReallySuppress", quote(&source.path.to_string_lossy()))
    }));
    let configuration = json!({"id":id,"version":version,"parent":std::process::id(),"executable":executable,
        "package":package,"size":size,"digest":digest,"kind":installation.kind,"status":status,
        "program":program,"arguments":arguments(installation,package),"elevate":installation.machine_wide,"ack":acknowledgement,"repair":repair});
    // Reusing a verified download after cancel/failure must not read the old
    // receipt as the outcome of the new helper.
    fs::write(&status, json!({"id":id,"state":"preparing"}).to_string())
        .map_err(|e| e.to_string())?;
    let encoded =
        base64::engine::general_purpose::STANDARD.encode(configuration.to_string().as_bytes());
    let script = format!("$config = ConvertFrom-Json ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{encoded}')))\n{}", include_str!("update_helper.ps1"));
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded_script = base64::engine::general_purpose::STANDARD.encode(bytes);
    let powershell = system.join("System32/WindowsPowerShell/v1.0/powershell.exe");
    // No global execution-policy changes, temporary script, or inherited pipes.
    let mut helper = Command::new(powershell)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand",
            &encoded_script,
        ])
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    loop {
        if let Some(value) = read_status(&status).filter(|value| value["id"] == id) {
            match value["state"].as_str() {
                Some("started" | "installed") => {
                    if let Some(mut locked) = recovery {
                        locked.source.path.clear();
                    }
                    return Ok((json!({"opened":true,"exit_required":true}), acknowledgement))
                }
                Some("canceled") => {
                    return Ok((json!({"opened":false,"canceled":true}), acknowledgement))
                }
                Some("failed") => {
                    return Err(value["message"]
                        .as_str()
                        .unwrap_or("Installer failed")
                        .to_string())
                }
                _ => {}
            }
        }
        if helper.try_wait().map_err(|e| e.to_string())?.is_some() {
            return Err("Update helper stopped before installer handoff".into());
        }
        // Keep the app running while the user handles UAC. Do not kill an
        // installer or an authorization prompt on an arbitrary timeout.
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn read_status(path: &Path) -> Option<Value> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 8192 {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub fn open_manual(installation: &Installation, package: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let system = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .ok_or("Cannot locate Windows")?;
    let is_msi = package
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("msi"));
    let program = if is_msi {
        system.join("System32/msiexec.exe")
    } else {
        package.to_path_buf()
    };
    let arguments = if is_msi {
        let directory = if installation.kind == Kind::Msi {
            format!(
                " INSTALLDIR={}",
                quote(&installation.directory.to_string_lossy())
            )
        } else {
            String::new()
        };
        format!(
            "/i {} /norestart{directory}",
            quote(&package.to_string_lossy())
        )
    } else if installation.kind == Kind::Nsis {
        format!("/UPDATE /D={}", installation.directory.to_string_lossy())
    } else {
        String::new()
    };
    let config = base64::engine::general_purpose::STANDARD.encode(
        json!({"program":program,"arguments":arguments})
            .to_string()
            .as_bytes(),
    );
    let script = format!("$ErrorActionPreference='Stop'; $c=ConvertFrom-Json ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{config}'))); $s=New-Object Diagnostics.ProcessStartInfo; $s.FileName=$c.program; $s.Arguments=$c.arguments; $s.UseShellExecute=$true; [Diagnostics.Process]::Start($s) | Out-Null");
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let output = Command::new(system.join("System32/WindowsPowerShell/v1.0/powershell.exe"))
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand",
            &base64::engine::general_purpose::STANDARD.encode(bytes),
        ])
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err("Windows could not open the installer, or authorization was canceled. Use the saved package and command to retry".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_powershell_helper_rejects_bad_hash_size_and_parent_before_launch() {
        use std::os::windows::process::CommandExt;
        let root = std::env::temp_dir().join(format!(
            "workplan-helper-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let package = root.join("package.exe");
        fs::write(&package, b"test").unwrap();
        let status = root.join("status.json");
        let powershell = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        for case in ["hash", "size", "parent", "repair_hash"] {
            fs::write(&status, json!({"id":case,"state":"preparing"}).to_string()).unwrap();
            let mut config = json!({"id":case,"version":"0.6.0","parent":std::process::id(),
                "executable":if case=="parent" {root.join("wrong-parent.exe")} else {std::env::current_exe().unwrap()},
                "package":package,"size":if case=="size" {5} else {4},"digest":"0".repeat(64),
                "kind":"nsis","status":status,"ack":root.join("ack"),"program":powershell,
                // Even a regression must not launch an installer or a visible
                // console. The fixture program is harmless and never elevated.
                "arguments":"-NoProfile -NonInteractive -WindowStyle Hidden -Command \"exit 23\"","elevate":false});
            if case == "repair_hash" {
                config["kind"] = json!("msi");
                config["digest"] = json!(format!("{:x}", Sha256::digest(b"test")));
                config["repair"] = json!({"package":package,"size":4,"digest":"0".repeat(64),"arguments":config["arguments"]});
            }
            let encoded =
                base64::engine::general_purpose::STANDARD.encode(config.to_string().as_bytes());
            let script = format!("$config=ConvertFrom-Json ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{encoded}')))\n{}",include_str!("update_helper.ps1"));
            let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let output = Command::new(&powershell)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-EncodedCommand",
                    &base64::engine::general_purpose::STANDARD.encode(bytes),
                ])
                .creation_flags(0x08000000)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let receipt = read_status(&status).unwrap();
            assert_eq!(receipt["state"], "failed");
            let message = receipt["message"].as_str().unwrap();
            assert!(
                message.contains(match case {
                        "hash" | "repair_hash" => "SHA-256",
                    "size" => "changed",
                    _ => "parent executable",
                }),
                "{case}: {message}"
            );
            assert_eq!(fs::read(&package).unwrap(), b"test");
            fs::remove_file(&status).unwrap();
        }
        fs::remove_file(package).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn native_installer_arguments_preserve_the_existing_directory_and_do_not_mix_formats() {
        let mut installation = Installation {
            kind: Kind::Msi,
            machine_wide: true,
            directory: "C:\\Program Files\\WorkPlan".into(),
            ..Default::default()
        };
        let args = arguments(&installation, Path::new("C:\\Users\\A B\\update.msi"));
        assert!(args.starts_with("/i \"C:\\Users\\A B\\update.msi\" /passive /norestart"));
        assert!(args.contains("INSTALLDIR=\"C:\\Program Files\\WorkPlan\""));
        assert!(!args.contains("AUTOLAUNCHAPP"));
        installation.kind = Kind::Nsis;
        assert_eq!(
            arguments(&installation, Path::new("C:\\update.exe")),
            "/S /UPDATE /D=C:\\Program Files\\WorkPlan"
        );
        assert_eq!(quote("C:\\Folder\\"), "\"C:\\Folder\\\\\"");
    }

    #[test]
    #[ignore = "requires a locally packaged WorkPlan MSI; reads it without installing"]
    fn reads_and_verifies_real_msi_identity_without_installing() {
        let path = std::path::PathBuf::from(std::env::var_os("WORKPLAN_TEST_MSI").unwrap());
        let (product, package) = msi_identity(&path).unwrap();
        assert!(valid_msi_code(&product) && valid_msi_code(&package));
        let directory = std::env::temp_dir().join(format!("workplan-msi-identity-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let temp = directory.join("original.msi");
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&temp).unwrap();
        let bytes = fs::read(path).unwrap();
        std::io::Write::write_all(&mut file, &bytes).unwrap();
        drop(file);
        let source = VerifiedMsiSource { path: temp, size: bytes.len() as u64, digest: format!("{:x}", Sha256::digest(&bytes)) };
        let expected = MissingMsiCache { version: env!("CARGO_PKG_VERSION").into(), product_code: product, package_code: package };
        let locked = verify_and_lock_source(source, &expected).unwrap();
        assert!(fs::OpenOptions::new().write(true).open(&locked.source.path).is_err());
        let rejected = MissingMsiCache { package_code: "{00000000-0000-0000-0000-000000000000}".into(), ..expected };
        let LockedMsiSource { _file, source } = locked;
        drop(_file);
        assert!(verify_and_lock_source(source, &rejected).err().unwrap().contains("does not match"));
    }
}
