#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager, RunEvent, WindowEvent,
};
#[cfg(any(target_os = "android", target_os = "ios"))]
use tauri::Manager;
use scraper::{Html, Selector};
use serde::Serialize;
use std::fs;
use std::io::{Read, Write};
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs};
use std::path::{Component, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_fs::{FilePath, FsExt, OpenOptions};
use tauri_plugin_opener::OpenerExt;
use url::Url;
use walkdir::WalkDir;
use base64::Engine;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod autostart;
mod device;
mod local_db;
mod snapshot_transfer;
mod local_paths;
mod updates;
mod update_download;
mod update_files;
mod update_install;
#[cfg(target_os = "windows")]
mod windows_update;
#[cfg(any(target_os = "linux", test))]
mod linux_update;
mod vault_guard;
mod locale;
mod command_execution;

static CLOSE_TO_QUIT: AtomicBool = AtomicBool::new(false);

/// Paths the user explicitly selected through a native file dialog in this session.
///
/// The dialog pick *is* the authorization grant, so the grant has to be recorded on
/// the side that owns the dialog. Previously the frontend picked the files and then
/// handed arbitrary paths back to `read_selected_text_files`, which meant anything
/// able to call that command — including a model-generated execution plan — could read
/// any file on disk. The backend now only reads back what it handed out.
static PICKED_FILE_GRANTS: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static OPENED_BACKUP_GRANTS: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static PENDING_BACKUP_OPENS: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// Stable root for relative paths and the default search location. The process
/// CWD is wrong for this: an autostarted app can inherit `System32` as its CWD,
/// which would both hide the user's files and widen the workspace allowlist to
/// a system directory.
static WORKSPACE_ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Directories the user authorized from Settings. This is backend state on
/// purpose: the file commands used to accept `trusted_dirs` from the caller, so
/// anything able to shape those arguments could expand its own read boundary.
static TRUSTED_DIRECTORIES: Mutex<Option<Vec<PathBuf>>> = Mutex::new(None);

fn set_workspace_root(path: PathBuf) {
    let _ = WORKSPACE_ROOT.set(path);
}

fn replace_trusted_directories(directories: Vec<PathBuf>) {
    if let Ok(mut guard) = TRUSTED_DIRECTORIES.lock() {
        *guard = Some(directories);
    }
}

fn trusted_directories_snapshot() -> Vec<PathBuf> {
    TRUSTED_DIRECTORIES
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_default()
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn default_workspace_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let documents = app.path().document_dir().ok();
    let mut candidates = Vec::new();
    if let Some(documents) = documents {
        candidates.push(documents.join("WorkPlan"));
    }
    if let Ok(data_dir) = app.path().app_data_dir() {
        candidates.push(data_dir.join("workspace"));
    }
    // Minimal Linux installs frequently have no XDG user dirs configured, so
    // `document_dir()` is None and the data dir may be on a read-only mount in
    // sandboxes. $HOME/WorkPlan keeps the workspace probe alive on Arch.
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join("WorkPlan"));
    }
    for candidate in candidates {
        if fs::create_dir_all(&candidate).is_ok() {
            return fs::canonicalize(&candidate).map_err(|e| e.to_string());
        }
    }
    Err("无法创建工作目录".to_string())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn default_workspace_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&data_dir).map_err(|e| format!("创建数据目录失败: {}", e))?;
    fs::canonicalize(&data_dir).map_err(|e| e.to_string())
}

fn grant_picked_paths<I: IntoIterator<Item = String>>(paths: I) {
    let Ok(mut guard) = PICKED_FILE_GRANTS.lock() else {
        return;
    };
    let grants = guard.get_or_insert_with(HashSet::new);
    for path in paths {
        grants.insert(path);
    }
}

fn is_path_granted(label: &str) -> bool {
    PICKED_FILE_GRANTS
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|grants| grants.contains(label)))
        .unwrap_or(false)
}

/// Authorize a path for reading: either the user picked it from a dialog this session,
/// or it lives under the workspace / a directory the user explicitly trusted.
fn ensure_readable_path(label: &str, path: &str, trusted_dirs: &[String]) -> Result<(), String> {
    if is_path_granted(label) {
        return Ok(());
    }
    ensure_local_path_allowed(path, trusted_dirs).map(|_| ())
}

/// Reduce an arbitrary caller-supplied filename to a single safe path segment.
///
/// `Path::join` replaces the whole base path when given an absolute path, and does not
/// collapse `..`, so an unsanitized filename here is a write-anywhere primitive.
fn sanitize_download_filename(filename: &str) -> Result<String, String> {
    // Reject rather than strip NUL: a name containing one is malformed, and silently
    // rewriting it could turn a rejected name into an accepted different one.
    if filename.contains('\0') {
        return Err("文件名无效".to_string());
    }
    let candidate = filename.trim();

    // Take the last segment under either separator; Windows accepts both.
    let basename = candidate
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('.')
        .trim();

    if basename.is_empty()
        || basename == "."
        || basename == ".."
        || basename.contains(':')
        || basename.chars().any(|c| c.is_control())
    {
        return Err("文件名无效".to_string());
    }

    // Windows device names are not real files: writing to them "succeeds"
    // without creating anything, so reject them on Windows.
    if cfg!(windows) && is_windows_reserved_name(basename) {
        return Err("文件名无效".to_string());
    }

    // Defense in depth: reject anything that still parses as more than one plain segment.
    let as_path = PathBuf::from(basename);
    let mut components = as_path.components();
    let Some(Component::Normal(only)) = components.next() else {
        return Err("文件名无效".to_string());
    };
    if components.next().is_some() {
        return Err("文件名无效".to_string());
    }

    Ok(only.to_string_lossy().to_string())
}

fn is_windows_reserved_name(basename: &str) -> bool {
    let stem = basename.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    let bytes = stem.as_bytes();
    bytes.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && bytes[3].is_ascii_digit()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalFileEntry {
    path: String,
    name: String,
    kind: String,
    size: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalFileReadResult {
    path: String,
    content: String,
    size: usize,
    truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalFileMutationResult {
    path: String,
    action: String,
    size: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LocalTextFilePayload {
    path: String,
    name: String,
    content: String,
    size: usize,
    truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenedBackupFile {
    path: String,
    name: String,
    kind: String,
    content: Option<String>,
}

fn normalize_opened_backup_path(path: &str) -> Result<PathBuf, String> {
    let candidate = PathBuf::from(path);
    if !candidate.extension().is_some_and(|extension| extension.to_string_lossy().eq_ignore_ascii_case("wpb")) {
        return Err("只支持 WorkPlan .wpb 备份文件".to_string());
    }
    let canonical = fs::canonicalize(&candidate).map_err(|e| format!("无法访问备份文件: {e}"))?;
    if !canonical.is_file() {
        return Err("备份路径不是文件".to_string());
    }
    Ok(canonical)
}

fn classify_opened_backup_bytes(bytes: &[u8]) -> Result<(String, Option<String>), String> {
    if local_db::is_local_backup_bytes(bytes) {
        return Ok(("localDatabase".to_string(), None));
    }
    let text = String::from_utf8(bytes.to_vec()).map_err(|_| "备份文件编码无效".to_string())?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|_| "不支持此备份格式或文件已损坏".to_string())?;
    match value.get("format").and_then(serde_json::Value::as_str) {
        Some("workplan-secure-backup") => Ok(("encryptedPackage".to_string(), Some(text))),
        Some("workplan-local-db") => Ok(("localDatabase".to_string(), None)),
        _ => Err("不支持此 WorkPlan 备份格式".to_string()),
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn queue_opened_backup(app: &tauri::AppHandle, path: &str) -> bool {
    let Ok(path) = normalize_opened_backup_path(path) else { return false; };
    let label = path.to_string_lossy().to_string();
    if let Ok(mut guard) = PENDING_BACKUP_OPENS.lock() {
        let pending = guard.get_or_insert_with(Vec::new);
        if !pending.contains(&label) {
            pending.push(label);
        }
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
    let _ = app.emit("backup-open-request", ());
    true
}

pub(crate) fn is_opened_backup_granted(path: &str) -> Result<String, String> {
    let canonical = normalize_opened_backup_path(path)?;
    let label = canonical.to_string_lossy().to_string();
    let granted = OPENED_BACKUP_GRANTS
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|grants| grants.contains(&label)))
        .unwrap_or(false);
    if !granted {
        return Err("备份文件未通过系统打开授权".to_string());
    }
    Ok(label)
}

pub(crate) fn revoke_opened_backup_grant(path: &str) {
    if let Ok(mut guard) = OPENED_BACKUP_GRANTS.lock() {
        if let Some(grants) = guard.as_mut() {
            grants.remove(path);
        }
    }
}

#[tauri::command]
fn take_pending_backup_open() -> Option<String> {
    let path = PENDING_BACKUP_OPENS.lock().ok().and_then(|mut guard| {
        guard.as_mut().and_then(|pending| if pending.is_empty() { None } else { Some(pending.remove(0)) })
    })?;
    OPENED_BACKUP_GRANTS.lock().ok()?.get_or_insert_with(HashSet::new).insert(path.clone());
    Some(path)
}

#[tauri::command]
fn revoke_opened_backup(path: String) {
    revoke_opened_backup_grant(&path);
}

#[tauri::command]
fn read_opened_backup(path: String) -> Result<OpenedBackupFile, String> {
    let canonical = PathBuf::from(is_opened_backup_granted(&path)?);
    let size = fs::metadata(&canonical).map_err(|e| e.to_string())?.len();
    if size > 64 * 1024 * 1024 {
        return Err("备份文件超过 64MB".to_string());
    }
    let bytes = fs::read(&canonical).map_err(|e| format!("读取备份文件失败: {e}"))?;
    let (kind, content) = classify_opened_backup_bytes(&bytes)?;
    let name = canonical.file_name().and_then(|value| value.to_str()).unwrap_or("WorkPlan.wpb").to_string();
    Ok(OpenedBackupFile {
        path: canonical.to_string_lossy().to_string(),
        name,
        kind,
        content,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MediaFilePayload {
    path: String,
    name: String,
    mime_type: String,
    base64_data: String,
    size: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WebSearchEntry {
    title: String,
    url: String,
    snippet: String,
    source: String,
}

fn current_workspace_root() -> Result<PathBuf, String> {
    if let Some(root) = WORKSPACE_ROOT.get() {
        return Ok(root.clone());
    }
    // Tests and early calls before setup fall back to the CWD.
    std::env::current_dir().map_err(|e| e.to_string())
}

fn normalize_pathbuf(path: PathBuf) -> Result<PathBuf, String> {
    let absolute = if path.is_absolute() {
        path
    } else {
        current_workspace_root()?.join(path)
    };

    let mut cursor = absolute.clone();
    let mut missing_segments = Vec::new();

    while !cursor.exists() {
        let Some(file_name) = cursor.file_name() else {
            return Err("无法解析目标路径".to_string());
        };
        missing_segments.push(file_name.to_os_string());
        let Some(parent) = cursor.parent() else {
            return Err("无法解析目标路径".to_string());
        };
        cursor = parent.to_path_buf();
    }

    let mut normalized = fs::canonicalize(&cursor).map_err(|e| e.to_string())?;
    for segment in missing_segments.iter().rev() {
        if segment == "." { continue; }
        if segment == ".." {
            if !normalized.pop() { return Err("路径不能越过文件系统根目录".into()); }
        } else {
            normalized.push(segment);
        }
    }

    Ok(normalized)
}

fn normalize_path(path: &str) -> Result<PathBuf, String> {
    let home = dirs::home_dir();
    let desktop = dirs::desktop_dir();
    normalize_pathbuf(local_paths::expand_aliases(path, home.as_deref(), desktop.as_deref(), cfg!(windows))?)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResolvedLocalPath { path: String, exists: bool, is_directory: bool, authorized: bool }

#[tauri::command]
fn resolve_local_path(path: String) -> Result<ResolvedLocalPath, String> {
    let normalized = normalize_path(&path)?;
    Ok(ResolvedLocalPath {
        exists: normalized.exists(), is_directory: normalized.is_dir(),
        authorized: ensure_local_path_allowed(&path, &[]).is_ok(),
        path: normalized.to_string_lossy().into_owned()
    })
}

fn allowed_local_roots(_caller_supplied: &[String]) -> Result<Vec<PathBuf>, String> {
    // `_caller_supplied` is intentionally ignored. The allowlist lives in the
    // backend and is populated by `set_trusted_directories`; accepting the
    // caller's list here let a crafted tool invocation authorize `C:\`.
    let mut roots = vec![normalize_pathbuf(current_workspace_root()?)?];
    roots.extend(trusted_directories_snapshot());
    roots.sort();
    roots.dedup();
    Ok(roots)
}

fn ensure_local_path_allowed(path: &str, trusted_dirs: &[String]) -> Result<PathBuf, String> {
    let normalized = normalize_path(path)?;
    let roots = allowed_local_roots(trusted_dirs)?;
    if roots.iter().any(|root| normalized.starts_with(root)) {
        return Ok(normalized);
    }

    Err(format!(
        "拒绝访问未授权路径：{}。仅允许工作目录和用户授权目录。",
        normalized.to_string_lossy()
    ))
}

fn ensure_mutation_allowed(path: &str, trusted_dirs: &[String]) -> Result<PathBuf, String> {
    ensure_local_path_allowed(path, trusted_dirs)
}

fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(addr) => {
            let octets = addr.octets();
            addr.is_loopback()
                || addr.is_private()
                || addr.is_link_local()
                || addr.is_multicast()
                || addr.is_broadcast()
                || addr.is_unspecified()
                || octets[0] == 0
                || (octets[0] == 100 && (64..=127).contains(&octets[1]))
                || (octets[0] == 198 && (octets[1] == 18 || octets[1] == 19))
        }
        IpAddr::V6(addr) => {
            if let Some(mapped) = addr.to_ipv4_mapped() {
                return is_blocked_ip(IpAddr::V4(mapped));
            }
            let segments = addr.segments();
            // Deprecated IPv4-compatible ::/96 (e.g. ::127.0.0.1), site-local
            // fec0::/10, and NAT64 64:ff9b::/96 can all reach IPv4 space that
            // the v4 checks above would reject.
            let is_v4_compatible = segments[..6].iter().all(|segment| *segment == 0);
            let is_site_local = (segments[0] & 0xffc0) == 0xfec0;
            let is_nat64 = segments[0] == 0x0064 && segments[1] == 0xff9b;
            let is_6to4_private = if segments[0] == 0x2002 {
                // 2002:AABB:CCDD::/48 embeds AABB:CCDD as the IPv4 address.
                let embedded = Ipv4Addr::new(
                    (segments[1] >> 8) as u8,
                    segments[1] as u8,
                    (segments[2] >> 8) as u8,
                    segments[2] as u8,
                );
                is_blocked_ip(IpAddr::V4(embedded))
            } else {
                false
            };
            addr.is_loopback()
                || addr.is_unspecified()
                || addr.is_multicast()
                || (segments[0] & 0xfe00) == 0xfc00
                || (segments[0] & 0xffc0) == 0xfe80
                || is_v4_compatible
                || is_site_local
                || is_nat64
                || is_6to4_private
        }
    }
}

fn is_blocked_host_name(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == "localhost" || host.ends_with(".localhost")
}

/// Validate a URL and return it alongside the addresses it resolved to.
///
/// The caller must pin the connection to these addresses. Validating a hostname and
/// then letting the HTTP client resolve it again leaves a DNS-rebinding window in
/// which the second lookup can return an internal address.
fn validate_public_http_url_resolved(raw_url: &str) -> Result<(Url, Vec<std::net::SocketAddr>), String> {
    let parsed = Url::parse(raw_url).map_err(|e| format!("URL 无效: {}", e))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("仅支持 http/https URL".to_string());
    }

    let host = parsed
        .host_str()
        .ok_or_else(|| "URL 缺少主机名".to_string())?
        .to_string();
    if is_blocked_host_name(&host) {
        return Err("拒绝访问本机地址".to_string());
    }

    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| "URL 缺少端口信息".to_string())?;

    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_blocked_ip(ip) {
            return Err("拒绝访问内网或本机地址".to_string());
        }
        return Ok((parsed, vec![std::net::SocketAddr::new(ip, port)]));
    }

    let mut resolved = Vec::new();
    for address in (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| format!("解析主机失败: {}", e))?
    {
        if is_blocked_ip(address.ip()) {
            return Err("拒绝访问解析到内网或本机地址的 URL".to_string());
        }
        resolved.push(address);
    }

    if resolved.is_empty() {
        return Err("主机未解析到可用地址".to_string());
    }

    Ok((parsed, resolved))
}

fn validate_public_http_url(raw_url: &str) -> Result<Url, String> {
    validate_public_http_url_resolved(raw_url).map(|(url, _)| url)
}

fn extract_duckduckgo_url(raw_url: &str) -> String {
    let prefixed = if raw_url.starts_with("http://") || raw_url.starts_with("https://") {
        raw_url.to_string()
    } else if raw_url.starts_with('/') {
        format!("https://html.duckduckgo.com{}", raw_url)
    } else {
        raw_url.to_string()
    };

    if let Ok(parsed) = Url::parse(&prefixed) {
        if let Some(decoded) = parsed
            .query_pairs()
            .find_map(|(key, value)| (key == "uddg").then(|| value.to_string()))
        {
            if let Ok(decoded_url) = Url::parse(&decoded) {
                if matches!(decoded_url.scheme(), "http" | "https") {
                    return decoded;
                }
            }
            return String::new();
        }

        if matches!(parsed.scheme(), "http" | "https") {
            return prefixed;
        }
    }

    String::new()
}

#[tauri::command]
async fn set_autostart(enable: bool) -> Result<bool, String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        autostart::set_autostart_registry(enable)
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = enable;
        Ok(true)
    }
}

#[tauri::command]
async fn get_autostart_status() -> Result<bool, String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        autostart::get_autostart_status()
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        Ok(false)
    }
}

#[tauri::command]
fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
fn get_workspace_root() -> Result<String, String> {
    Ok(normalize_pathbuf(current_workspace_root()?)?
        .to_string_lossy()
        .to_string())
}

/// Replace the backend allowlist with the directories the user configured.
///
/// The command normalizes and checks each directory once; callers of the file
/// commands can no longer widen their own read scope by passing `trustedDirs`.
#[tauri::command]
fn set_trusted_directories(directories: Vec<String>) -> Result<Vec<String>, String> {
    let mut accepted: Vec<PathBuf> = Vec::new();
    for raw in directories {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with("content://") {
            continue;
        }
        let Ok(path) = normalize_path(trimmed) else {
            continue;
        };
        if !path.is_dir() {
            continue;
        }
        if !accepted.iter().any(|existing| existing == &path) {
            accepted.push(path);
        }
    }
    let report = accepted
        .iter()
        .map(|path| path.to_string_lossy().to_string())
        .collect();
    replace_trusted_directories(accepted);
    Ok(report)
}

#[tauri::command]
async fn search_local_files(
    root: Option<String>,
    query: String,
    max_results: Option<usize>,
    trusted_dirs: Option<Vec<String>>,
    include_report: Option<bool>,
    search_options: Option<LocalFileSearchOptions>,
) -> Result<serde_json::Value, String> {
    let trusted_dirs = trusted_dirs.unwrap_or_default();
    let root_path = match root {
        Some(value) if !value.trim().is_empty() => {
            ensure_local_path_allowed(&value, &trusted_dirs)?
        }
        _ => normalize_pathbuf(current_workspace_root()?)?,
    };
    if !root_path.exists() {
        return Err(format!("搜索根目录不存在：{}", root_path.to_string_lossy()));
    }

    let limit = max_results.unwrap_or(200).clamp(1, 5000);
    tauri::async_runtime::spawn_blocking(move || {
        let report = search_file_report_with_options(&root_path, &query, limit, &search_options.unwrap_or_default())?;
        if include_report.unwrap_or(false) { Ok(report) } else { Ok(report["entries"].clone()) }
    }).await.map_err(|e| e.to_string())?
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocalFileSearchOptions {
    offset: Option<usize>,
    kind: Option<String>,
    extensions: Option<Vec<String>>,
    recursive: Option<bool>,
    max_depth: Option<usize>,
    summary_only: Option<bool>,
    include_generated: Option<bool>,
}

#[cfg(test)]
fn search_file_report(root_path: &std::path::Path, query: &str, limit: usize) -> Result<serde_json::Value, String> {
    search_file_report_with_options(root_path, query, limit, &LocalFileSearchOptions::default())
}

fn search_file_report_with_options(root_path: &std::path::Path, query: &str, limit: usize, options: &LocalFileSearchOptions) -> Result<serde_json::Value, String> {
    if !root_path.is_dir() { return Err("搜索目标不是有效目录".into()); }
    let needle = query.trim().to_lowercase();
    let mut entries = Vec::new();
    let sensitive = [".workplan", ".ssh", ".gnupg", "appdata"];
    let generated = ["node_modules", ".git", ".venv", "venv", "target", ".playwright-cli", ".playwright-mcp", "playwright-report", "test-results", ".next", ".nuxt", ".svelte-kit", ".cache", "__pycache__"];
    let excluded: Vec<&str> = sensitive.into_iter().chain(generated.into_iter().filter(|_| !options.include_generated.unwrap_or(false))).collect();
    let recursive = options.recursive.unwrap_or(true);
    let max_depth = if recursive { options.max_depth.unwrap_or(64).clamp(1, 256) } else { 1 };
    let offset = options.offset.unwrap_or(0).min(1_000_000);
    let extensions: Vec<String> = options.extensions.as_deref().unwrap_or(&[]).iter().map(|value| value.trim_start_matches('.').to_lowercase()).collect();
    let mut matched = 0usize;
    let mut files = 0usize;
    let mut directories = 0usize;
    let mut by_extension = std::collections::BTreeMap::<String, usize>::new();
    let mut scanned = 0usize;
    let mut errors = 0usize;
    let mut depth_limited = false;
    let mut stop_reason = "complete";
    let started = std::time::Instant::now();
    for entry in WalkDir::new(root_path)
        .follow_links(false)
        .max_depth(max_depth)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| entry.depth() == 0 || !entry.file_type().is_dir()
            || !excluded.contains(&entry.file_name().to_string_lossy().to_lowercase().as_str()))
    {
        if scanned >= 1_000_000 { stop_reason = "entry_limit"; break; }
        if started.elapsed() >= std::time::Duration::from_secs(30) { stop_reason = "time_limit"; break; }
        let entry = match entry { Ok(value) => value, Err(_) => { errors += 1; continue; } };
        scanned += 1;
        if recursive && entry.depth() == max_depth && entry.file_type().is_dir() { depth_limited = true; }
        let path = entry.path();
        if path == root_path {
            continue;
        }

        let path_text = path.to_string_lossy().to_lowercase();
        let name_text = entry.file_name().to_string_lossy().to_lowercase();
        if !needle.is_empty() && !path_text.contains(&needle) && !name_text.contains(&needle) {
            continue;
        }
        let is_dir = entry.file_type().is_dir();
        if !is_dir && !entry.file_type().is_file() { continue; }
        if options.kind.as_deref() == Some("file") && is_dir || options.kind.as_deref() == Some("directory") && !is_dir { continue; }
        let extension = path.extension().map(|value| value.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !extensions.is_empty() && (is_dir || !extensions.contains(&extension)) { continue; }
        matched += 1;
        if is_dir { directories += 1; } else { files += 1; *by_extension.entry(extension).or_default() += 1; }
        // Count the entire scope independently of the returned page size.
        if options.summary_only.unwrap_or(false) || matched <= offset || entries.len() >= limit { continue; }
        let metadata = entry.metadata().ok();
        entries.push(LocalFileEntry {
            path: path.to_string_lossy().to_string(),
            name: entry.file_name().to_string_lossy().to_string(),
            kind: if entry.file_type().is_dir() {
                "directory".to_string()
            } else {
                "file".to_string()
            },
            size: metadata.map(|item| item.len()).unwrap_or(0),
        });
    }

    Ok(serde_json::json!({
        "root": root_path.to_string_lossy(), "query": query, "entries": entries,
        "recursive": recursive, "maxDepth": max_depth, "scanned": scanned, "skippedErrors": errors,
        "stopReason": if stop_reason == "complete" && depth_limited { "depth_limit" } else { stop_reason },
        "truncated": stop_reason != "complete" || errors > 0 || depth_limited,
        "excludedDirectories": excluded, "offset": offset, "returned": entries.len(),
        "totalMatched": matched, "counts": { "files": files, "directories": directories, "byExtension": by_extension },
        "countComplete": stop_reason == "complete" && errors == 0 && !depth_limited,
        "hasMore": !options.summary_only.unwrap_or(false) && matched > offset.saturating_add(entries.len()),
        "nextOffset": if !options.summary_only.unwrap_or(false) && matched > offset.saturating_add(entries.len()) { Some(offset + entries.len()) } else { None },
        "filters": { "kind": options.kind, "extensions": extensions, "includeGenerated": options.include_generated.unwrap_or(false) }
    }))
}

#[tauri::command]
async fn read_local_file(
    path: String,
    max_bytes: Option<usize>,
    trusted_dirs: Option<Vec<String>>,
) -> Result<LocalFileReadResult, String> {
    let trusted_dirs = trusted_dirs.unwrap_or_default();
    let normalized = ensure_local_path_allowed(&path, &trusted_dirs)?;
    let limit = max_bytes.unwrap_or(120_000).clamp(512, 256_000);
    tauri::async_runtime::spawn_blocking(move || {
        let file = fs::File::open(&normalized).map_err(|e| format!("读取文件失败 {}: {}", normalized.to_string_lossy(), e))?;
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        let mut bytes = Vec::new();
        file.take(limit as u64).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.contains(&0) { return Err("目标不是可安全读取的文本文件，请先转换为文本".into()); }
        Ok(LocalFileReadResult {
            path: normalized.to_string_lossy().into_owned(), content: String::from_utf8_lossy(&bytes).into_owned(),
            size: usize::try_from(size).unwrap_or(usize::MAX), truncated: size > bytes.len() as u64
        })
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn write_local_file(
    path: String,
    content: String,
    trusted_dirs: Vec<String>,
) -> Result<LocalFileMutationResult, String> {
    let normalized = ensure_mutation_allowed(&path, &trusted_dirs)?;
    let Some(parent) = normalized.parent() else {
        return Err("目标文件缺少父目录".to_string());
    };
    fs::create_dir_all(parent)
        .map_err(|e| format!("创建目录失败 {}: {}", parent.to_string_lossy(), e))?;
    fs::write(&normalized, content.as_bytes())
        .map_err(|e| format!("写入文件失败 {}: {}", normalized.to_string_lossy(), e))?;

    Ok(LocalFileMutationResult {
        path: normalized.to_string_lossy().to_string(),
        action: "write".to_string(),
        size: content.len(),
    })
}

#[tauri::command]
async fn delete_local_file(
    path: String,
    trusted_dirs: Vec<String>,
) -> Result<LocalFileMutationResult, String> {
    let normalized = ensure_mutation_allowed(&path, &trusted_dirs)?;
    let metadata = fs::metadata(&normalized)
        .map_err(|e| format!("读取文件元数据失败 {}: {}", normalized.to_string_lossy(), e))?;
    if metadata.is_dir() {
        return Err(format!(
            "当前仅支持删除单个文件，不支持删除目录：{}",
            normalized.to_string_lossy()
        ));
    }
    fs::remove_file(&normalized)
        .map_err(|e| format!("删除文件失败 {}: {}", normalized.to_string_lossy(), e))?;

    Ok(LocalFileMutationResult {
        path: normalized.to_string_lossy().to_string(),
        action: "delete".to_string(),
        size: metadata.len() as usize,
    })
}

#[tauri::command]
async fn search_web(
    query: String,
    max_results: Option<usize>,
) -> Result<Vec<WebSearchEntry>, String> {
    let needle = query.trim();
    if needle.is_empty() {
        return Ok(Vec::new());
    }

    let limit = max_results.unwrap_or(6).clamp(1, 10);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(concat!(
            "Mozilla/5.0 (compatible; WorkPlan/",
            env!("CARGO_PKG_VERSION"),
            "; +https://github.com/MakotoArai-CN/WorkPlan-with-AI)"
        ))
        .build()
        .map_err(|e| e.to_string())?;

    let response = client
        .get("https://html.duckduckgo.com/html/")
        .query(&[("q", needle)])
        .send()
        .await
        .map_err(|e| format!("网页搜索请求失败: {}", e))?;

    if !response.status().is_success() {
        return Err(format!("网页搜索失败: HTTP {}", response.status()));
    }

    let html = response
        .text()
        .await
        .map_err(|e| format!("读取搜索结果失败: {}", e))?;

    let document = Html::parse_document(&html);
    let result_selector = Selector::parse(".result").map_err(|e| e.to_string())?;
    let title_selector = Selector::parse("a.result__a").map_err(|e| e.to_string())?;
    let snippet_selector = Selector::parse(".result__snippet").map_err(|e| e.to_string())?;

    let mut entries = Vec::new();
    for result in document.select(&result_selector) {
        if entries.len() >= limit {
            break;
        }

        let Some(title_link) = result.select(&title_selector).next() else {
            continue;
        };

        let title = title_link
            .text()
            .collect::<Vec<_>>()
            .join("")
            .trim()
            .to_string();
        let raw_url = title_link.value().attr("href").unwrap_or("").trim();
        let url = extract_duckduckgo_url(raw_url);
        let snippet = result
            .select(&snippet_selector)
            .next()
            .map(|item| item.text().collect::<Vec<_>>().join("").trim().to_string())
            .unwrap_or_default();

        if title.is_empty() || url.is_empty() {
            continue;
        }

        entries.push(WebSearchEntry {
            title,
            url,
            snippet,
            source: "DuckDuckGo".to_string(),
        });
    }

    Ok(entries)
}

#[tauri::command]
async fn fetch_web_content(url: String, max_chars: Option<usize>) -> Result<String, String> {
    let url = url.trim().to_string();
    if url.is_empty() {
        return Err("URL 不能为空".to_string());
    }
    let mut current_url = validate_public_http_url(&url)?;

    let limit = max_chars.unwrap_or(4000).clamp(200, 12000);
    // Follow redirects manually so every hop is re-validated and its DNS answer
    // is pinned. reqwest's redirect policy only validates the URL; the client
    // would re-resolve a new host at connect time (DNS rebinding TOCTOU).
    let mut response = None;
    for _ in 0..=5 {
        let (safe_url, resolved) = validate_public_http_url_resolved(current_url.as_str())?;
        let mut builder = reqwest::Client::builder()
            .user_agent(concat!(
                "Mozilla/5.0 (compatible; WorkPlan/",
                env!("CARGO_PKG_VERSION"),
                "; +https://github.com/MakotoArai-CN/WorkPlan-with-AI)"
            ))
            .timeout(std::time::Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none());

        if let Some(host) = safe_url.host_str() {
            if host.parse::<IpAddr>().is_err() && !resolved.is_empty() {
                builder = builder.resolve_to_addrs(host, &resolved);
            }
        }

        let client = builder.build().map_err(|e| e.to_string())?;
        let hop = client
            .get(safe_url.clone())
            .send()
            .await
            .map_err(|e| format!("请求失败: {}", e))?;

        if hop.status().is_redirection() {
            let location = hop
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            if let Some(location) = location {
                current_url = safe_url
                    .join(&location)
                    .map_err(|e| format!("重定向地址无效: {}", e))?;
                continue;
            }
        }

        response = Some(hop);
        break;
    }

    let response = response.ok_or_else(|| "重定向次数过多".to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }

    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    if !content_type.contains("text/html") && !content_type.contains("text/plain") {
        return Err(format!("不支持的内容类型: {}", content_type));
    }

    // Cap the body: the URL can come from AI-generated plans, and an endpoint that
    // streams indefinitely would otherwise exhaust memory.
    const MAX_BODY_BYTES: usize = 5 * 1024 * 1024;
    let mut body = Vec::new();
    let mut stream = response;
    while let Some(chunk) = stream
        .chunk()
        .await
        .map_err(|e| format!("读取内容失败: {}", e))?
    {
        body.extend_from_slice(&chunk);
        if body.len() >= MAX_BODY_BYTES {
            body.truncate(MAX_BODY_BYTES);
            break;
        }
    }
    let html = String::from_utf8_lossy(&body).to_string();

    // Parse HTML and extract text content
    let document = Html::parse_document(&html);

    // Remove script, style, nav, footer, header tags
    let skip_tags: std::collections::HashSet<&str> =
        ["script", "style", "nav", "footer", "header", "aside", "noscript", "svg", "form"]
            .iter()
            .copied()
            .collect();

    let mut text_parts: Vec<String> = Vec::new();

    fn extract_text(
        node: ego_tree::NodeRef<scraper::Node>,
        skip_tags: &std::collections::HashSet<&str>,
        parts: &mut Vec<String>,
    ) {
        match node.value() {
            scraper::Node::Text(t) => {
                let trimmed = t.text.trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_string());
                }
            }
            scraper::Node::Element(el) => {
                if skip_tags.contains(el.name()) {
                    return;
                }
                for child in node.children() {
                    extract_text(child, skip_tags, parts);
                }
                // Add line break after block elements
                let block_tags = ["p", "div", "br", "h1", "h2", "h3", "h4", "h5", "h6", "li", "tr", "blockquote", "pre", "article", "section"];
                if block_tags.contains(&el.name()) {
                    parts.push("\n".to_string());
                }
            }
            _ => {
                for child in node.children() {
                    extract_text(child, skip_tags, parts);
                }
            }
        }
    }

    let root = document.tree.root();
    for child in root.children() {
        extract_text(child, &skip_tags, &mut text_parts);
    }

    let mut result = text_parts.join(" ");
    // Clean up whitespace
    result = result
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");

    // Truncate. The limit is a character budget (CJK text would otherwise get
    // up to ~4x the requested bytes because `len()` counts UTF-8 bytes).
    if result.chars().count() > limit {
        let truncated: String = result.chars().take(limit).collect();
        result = format!("{}...[已截断]", truncated);
    }

    Ok(result)
}

/// Exports send text as-is, but binary formats (PDF) can only cross the IPC
/// boundary as base64, optionally still wrapped in a `data:` URL by the producer.
fn decode_save_payload(content: &str, is_base64: bool) -> Result<Vec<u8>, String> {
    if !is_base64 {
        return Ok(content.as_bytes().to_vec());
    }

    let payload = if content.starts_with("data:") {
        match content.find(',') {
            Some(idx) => &content[idx + 1..],
            None => return Err("无效的 data URL".to_string()),
        }
    } else {
        content
    };

    base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .map_err(|e| format!("解码文件内容失败: {}", e))
}

#[tauri::command]
async fn save_file_to_downloads(
    app: tauri::AppHandle,
    filename: String,
    content: String,
    base64: Option<bool>,
) -> Result<String, String> {
    let filename = sanitize_download_filename(&filename)?;
    let bytes = decode_save_payload(&content, base64.unwrap_or(false))?;

    // Determine downloads directory based on platform
    let download_dir = {
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            // On Android/iOS: use app's external data dir or fallback to app data dir
            app.path()
                .download_dir()
                .or_else(|_| app.path().app_data_dir())
                .map_err(|e| format!("无法获取下载目录: {}", e))?
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let _ = &app;
            dirs::download_dir().unwrap_or_else(|| {
                dirs::home_dir()
                    .map(|h| h.join("Downloads"))
                    .unwrap_or_else(|| PathBuf::from("."))
            })
        }
    };

    fs::create_dir_all(&download_dir)
        .map_err(|e| format!("创建下载目录失败: {}", e))?;

    let mut target = download_dir.join(&filename);

    // If file already exists, add a number suffix to avoid overwriting
    if target.exists() {
        let stem = target.file_stem().unwrap_or_default().to_string_lossy().to_string();
        let ext = target.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let mut counter = 1u32;
        loop {
            target = download_dir.join(format!("{} ({}){}", stem, counter, ext));
            if !target.exists() {
                break;
            }
            counter += 1;
            if counter > 999 {
                return Err("文件名冲突过多".to_string());
            }
        }
    }

    fs::write(&target, &bytes)
        .map_err(|e| format!("写入文件失败: {}", e))?;

    Ok(target.to_string_lossy().to_string())
}

#[tauri::command]
async fn save_file_via_dialog(
    app: tauri::AppHandle,
    filename: String,
    content: String,
    filters: Option<Vec<serde_json::Value>>,
    base64: Option<bool>,
) -> Result<String, String> {
    // The user confirms the final location in the save dialog, but the suggested name
    // still goes through sanitization so a crafted default cannot smuggle in separators.
    let filename = sanitize_download_filename(&filename)?;
    let bytes = decode_save_payload(&content, base64.unwrap_or(false))?;

    let mut dialog_builder = app.dialog().file().set_file_name(&filename);

    if let Some(items) = filters {
        for item in items {
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Files")
                .to_string();
            let extensions = item
                .get("extensions")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|entry| entry.as_str().map(|s| s.to_string()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();

            if !extensions.is_empty() {
                let ext_refs = extensions.iter().map(|s| s.as_str()).collect::<Vec<_>>();
                dialog_builder = dialog_builder.add_filter(&name, &ext_refs);
            }
        }
    }

    let Some(file_path) = dialog_builder.blocking_save_file() else {
        // Machine-readable prefix: the frontend must tell a deliberate cancel apart
        // from a real failure, otherwise it reports a phantom "export succeeded".
        return Err("CANCELLED:用户取消了保存".to_string());
    };
    let target_label = file_path.to_string();

    match file_path.clone() {
        FilePath::Url(_) => {
            let mut options = OpenOptions::default();
            options.write(true).create(true).truncate(true);
            let mut file = app
                .fs()
                .open(file_path, options)
                .map_err(|e| format!("写入文件失败: {}", e))?;
            file.write_all(&bytes)
                .map_err(|e| format!("写入文件失败: {}", e))?;
        }
        FilePath::Path(target) => {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {}", e))?;
            }
            fs::write(&target, &bytes).map_err(|e| format!("写入文件失败: {}", e))?;
        }
    }

    Ok(target_label)
}

/// Open a native file picker and record every selection as an authorized read.
///
/// Runs in the backend so the grant is recorded where the user actually consents,
/// rather than trusting a path list that came back through the webview.
#[tauri::command]
async fn pick_files_for_read(
    app: tauri::AppHandle,
    filters: Option<Vec<serde_json::Value>>,
) -> Result<Vec<String>, String> {
    let mut dialog_builder = app.dialog().file();

    if let Some(items) = filters {
        for item in items {
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Files")
                .to_string();
            let extensions = item
                .get("extensions")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|entry| entry.as_str().map(|s| s.to_string()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();

            if !extensions.is_empty() {
                let ext_refs = extensions.iter().map(|s| s.as_str()).collect::<Vec<_>>();
                dialog_builder = dialog_builder.add_filter(&name, &ext_refs);
            }
        }
    }

    let Some(selected) = dialog_builder.blocking_pick_files() else {
        return Ok(Vec::new());
    };

    let labels = selected
        .into_iter()
        .map(|file_path| file_path.to_string())
        .collect::<Vec<_>>();
    grant_picked_paths(labels.clone());

    Ok(labels)
}

#[tauri::command]
async fn read_selected_text_files(
    app: tauri::AppHandle,
    paths: Vec<String>,
    max_bytes: Option<usize>,
    trusted_dirs: Option<Vec<String>>,
) -> Result<Vec<LocalTextFilePayload>, String> {
    let trusted_dirs = trusted_dirs.unwrap_or_default();
    let limit = max_bytes.unwrap_or(128_000).clamp(1_024, 512_000);
    let mut items = Vec::new();

    for raw_path in paths {
        let file_path = raw_path
            .parse::<FilePath>()
            .unwrap_or_else(|_| FilePath::Path(PathBuf::from(&raw_path)));
        let label = file_path.to_string();

        let bytes = match &file_path {
            FilePath::Url(_) => {
                if !is_path_granted(&label) {
                    return Err(format!("拒绝访问未授权路径：{}", label));
                }
                app.fs()
                    .read(file_path.clone())
                    .map_err(|e| format!("读取文件失败 {}: {}", label, e))?
            }
            FilePath::Path(path) => {
                let normalized = normalize_pathbuf(path.clone())?;
                ensure_readable_path(&label, &normalized.to_string_lossy(), &trusted_dirs)?;
                let metadata = fs::metadata(&normalized)
                    .map_err(|e| format!("读取文件元数据失败 {}: {}", normalized.to_string_lossy(), e))?;
                if metadata.is_dir() {
                    continue;
                }
                fs::read(&normalized)
                    .map_err(|e| format!("读取文件失败 {}: {}", normalized.to_string_lossy(), e))?
            }
        };
        let truncated = bytes.len() > limit;
        let slice = if truncated { &bytes[..limit] } else { bytes.as_slice() };
        let content = String::from_utf8_lossy(slice).to_string();
        items.push(LocalTextFilePayload {
            path: label.clone(),
            name: extract_file_name(&label),
            content,
            size: bytes.len(),
            truncated,
        });
    }

    Ok(items)
}

fn extract_file_name(path: &str) -> String {
    if let Some(name) = path.rsplit('/').next().filter(|value| !value.is_empty()) {
        return name.to_string();
    }
    if let Some(name) = path.rsplit('\\').next().filter(|value| !value.is_empty()) {
        return name.to_string();
    }
    path.to_string()
}

fn mime_from_extension(path: &str) -> String {
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        "aac" => "audio/aac",
        "m4a" => "audio/mp4",
        "wma" => "audio/x-ms-wma",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
    .to_string()
}

#[tauri::command]
async fn read_binary_files(
    app: tauri::AppHandle,
    paths: Vec<String>,
    max_bytes: Option<usize>,
    trusted_dirs: Option<Vec<String>>,
) -> Result<Vec<MediaFilePayload>, String> {
    let trusted_dirs = trusted_dirs.unwrap_or_default();
    let limit = max_bytes.unwrap_or(10_000_000).clamp(1_024, 50_000_000);
    let mut items = Vec::new();

    for raw_path in paths {
        let file_path = raw_path
            .parse::<FilePath>()
            .unwrap_or_else(|_| FilePath::Path(PathBuf::from(&raw_path)));
        let label = file_path.to_string();

        let bytes = match &file_path {
            FilePath::Url(_) => {
                if !is_path_granted(&label) {
                    return Err(format!("拒绝访问未授权路径：{}", label));
                }
                app.fs()
                    .read(file_path.clone())
                    .map_err(|e| format!("读取文件失败 {}: {}", label, e))?
            }
            FilePath::Path(path) => {
                let normalized = normalize_pathbuf(path.clone())?;
                ensure_readable_path(&label, &normalized.to_string_lossy(), &trusted_dirs)?;
                let metadata = fs::metadata(&normalized)
                    .map_err(|e| format!("读取文件元数据失败 {}: {}", normalized.to_string_lossy(), e))?;
                if metadata.is_dir() {
                    continue;
                }
                if metadata.len() as usize > limit {
                    return Err(format!(
                        "文件过大 {}: {} 字节（上限 {} 字节）",
                        normalized.to_string_lossy(),
                        metadata.len(),
                        limit
                    ));
                }
                fs::read(&normalized)
                    .map_err(|e| format!("读取文件失败 {}: {}", normalized.to_string_lossy(), e))?
            }
        };

        let name = extract_file_name(&label);
        let mime_type = mime_from_extension(&name);
        let base64_data = base64::engine::general_purpose::STANDARD.encode(&bytes);

        items.push(MediaFilePayload {
            path: label,
            name,
            mime_type,
            base64_data,
            size: bytes.len(),
        });
    }

    Ok(items)
}

#[tauri::command]
async fn open_github(app: tauri::AppHandle) -> Result<(), String> {
    app.opener()
        .open_url(
            "https://github.com/MakotoArai-CN/WorkPlan-with-AI",
            None::<&str>,
        )
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_releases(app: tauri::AppHandle) -> Result<(), String> {
    app.opener()
        .open_url(
            "https://github.com/MakotoArai-CN/WorkPlan-with-AI/releases",
            None::<&str>,
        )
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn set_close_to_quit(value: bool) {
    CLOSE_TO_QUIT.store(value, Ordering::SeqCst);
}

#[tauri::command]
fn get_close_to_quit() -> bool {
    CLOSE_TO_QUIT.load(Ordering::SeqCst)
}

#[tauri::command]
fn exit_app(app: tauri::AppHandle) {
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_dispatch_checks_format_signatures_and_json_identity() {
        assert_eq!(classify_opened_backup_bytes(b"WPBP2payload").unwrap(), ("localDatabase".into(), None));
        assert_eq!(classify_opened_backup_bytes(b"WPDB2payload").unwrap(), ("localDatabase".into(), None));
        let encrypted = br#"{"format":"workplan-secure-backup","version":2}"#;
        assert_eq!(classify_opened_backup_bytes(encrypted).unwrap(), ("encryptedPackage".into(), Some(String::from_utf8(encrypted.to_vec()).unwrap())));
        assert_eq!(classify_opened_backup_bytes(br#"{"format":"workplan-local-db","version":1}"#).unwrap(), ("localDatabase".into(), None));
        assert!(classify_opened_backup_bytes(b"not a backup").is_err());
        assert!(classify_opened_backup_bytes(br#"{"format":"other"}"#).is_err());
    }

    #[test]
    fn sanitize_download_filename_keeps_plain_names() {
        assert_eq!(sanitize_download_filename("report.md").unwrap(), "report.md");
        assert_eq!(
            sanitize_download_filename("  generated_123.png  ").unwrap(),
            "generated_123.png"
        );
        assert_eq!(sanitize_download_filename("报告 2026.csv").unwrap(), "报告 2026.csv");
    }

    #[test]
    fn sanitize_download_filename_strips_traversal() {
        // Relative escapes collapse to their final segment.
        assert_eq!(sanitize_download_filename("../../evil.bat").unwrap(), "evil.bat");
        assert_eq!(
            sanitize_download_filename("..\\..\\Startup\\evil.bat").unwrap(),
            "evil.bat"
        );
        assert_eq!(sanitize_download_filename("sub/dir/note.txt").unwrap(), "note.txt");
    }

    #[test]
    fn sanitize_download_filename_reduces_absolute_paths_to_basename() {
        // Absolute paths would otherwise replace the download dir entirely via
        // Path::join; they must collapse to a bare name inside Downloads.
        assert_eq!(
            sanitize_download_filename("C:\\Windows\\System32\\evil.exe").unwrap(),
            "evil.exe"
        );
        assert_eq!(
            sanitize_download_filename("C:/Windows/evil.exe").unwrap(),
            "evil.exe"
        );
        assert_eq!(sanitize_download_filename("/etc/cron.d/evil").unwrap(), "evil");
    }

    #[test]
    fn sanitize_download_filename_rejects_unusable_names() {
        // Drive-relative names like "C:evil.exe" resolve against the process CWD
        // on Windows rather than Downloads, so they are refused outright.
        assert!(sanitize_download_filename("C:evil.exe").is_err());
        assert!(sanitize_download_filename("").is_err());
        assert!(sanitize_download_filename("   ").is_err());
        assert!(sanitize_download_filename("..").is_err());
        assert!(sanitize_download_filename("/").is_err());
        assert!(sanitize_download_filename("evil\0.txt").is_err());
        if cfg!(windows) {
            // Device names open the null device and report a successful save
            // without creating a file.
            assert!(sanitize_download_filename("NUL").is_err());
            assert!(sanitize_download_filename("con.txt").is_err());
            assert!(sanitize_download_filename("COM1.log").is_err());
            assert!(sanitize_download_filename("LPT9").is_err());
            assert!(sanitize_download_filename("console.txt").is_ok());
        }
    }

    #[test]
    fn caller_supplied_trusted_dirs_do_not_expand_the_allowlist() {
        let caller_dir = std::env::temp_dir();
        let roots = allowed_local_roots(&[caller_dir.to_string_lossy().to_string()]).unwrap();
        let normalized_caller = normalize_pathbuf(caller_dir).unwrap();
        assert!(!roots.iter().any(|root| root == &normalized_caller));
        let workspace = normalize_pathbuf(current_workspace_root().unwrap()).unwrap();
        assert!(roots.iter().any(|root| root == &workspace));
    }

    #[test]
    fn ungranted_paths_are_rejected_outside_trusted_roots() {
        // A path the user never picked, outside workspace and trusted dirs, must fail.
        let outside = if cfg!(windows) {
            "C:\\Windows\\System32\\drivers\\etc\\hosts"
        } else {
            "/etc/passwd"
        };
        assert!(!is_path_granted(outside));
        assert!(ensure_readable_path(outside, outside, &[]).is_err());
    }

    #[test]
    fn granted_paths_bypass_root_check_only_after_being_picked() {
        let label = "/tmp/workplan-test-grant-fixture.txt";
        assert!(!is_path_granted(label));
        assert!(ensure_readable_path(label, label, &[]).is_err());

        grant_picked_paths([label.to_string()]);

        assert!(is_path_granted(label));
        // Once granted, authorization succeeds without touching the filesystem roots.
        assert!(ensure_readable_path(label, label, &[]).is_ok());
    }

    #[test]
    fn workspace_paths_remain_readable_without_a_grant() {
        let workspace = normalize_pathbuf(current_workspace_root().unwrap()).unwrap();
        let inside = workspace.join("Cargo.toml");
        let label = inside.to_string_lossy().to_string();
        assert!(ensure_readable_path(&label, &label, &[]).is_ok());
    }

    #[test]
    fn nonexistent_segments_cannot_hide_parent_traversal_from_permission_checks() {
        let workspace = normalize_pathbuf(current_workspace_root().unwrap()).unwrap();
        let candidate = workspace.join("missing-path-security-fixture").join("..").join("..").join("outside-path-security-fixture");
        let normalized = normalize_pathbuf(candidate.clone()).unwrap();
        assert!(!normalized.starts_with(&workspace));
        assert!(!normalized.components().any(|part| matches!(part, Component::ParentDir)));
        assert!(ensure_local_path_allowed(&candidate.to_string_lossy(), &[]).is_err());
    }

    #[test]
    fn file_search_reports_scope_recursion_limits_and_excludes_dependency_trees() {
        let mut random=[0u8;16];getrandom::fill(&mut random).unwrap();
        let root=std::env::temp_dir().join(format!("workplan-search-{}",random.iter().map(|b|format!("{b:02x}")).collect::<String>()));
        let project=root.join("Desktop").join("GPT");
        let dependencies=project.join("node_modules");
        fs::create_dir_all(&dependencies).unwrap();
        fs::write(project.join("README.md"),"synthetic project fixture").unwrap();
        fs::write(dependencies.join("hidden.js"),"dependency fixture").unwrap();
        let report=search_file_report(&root.join("Desktop"),"GPT",40).unwrap();
        assert_eq!(report["recursive"],true);
        assert!(report["entries"].as_array().unwrap().iter().any(|entry|entry["name"]=="README.md"));
        assert!(!report["entries"].to_string().contains("hidden.js"));
        let capped=search_file_report(&root.join("Desktop"),"",1).unwrap();
        assert_eq!(capped["stopReason"],"complete");assert_eq!(capped["truncated"],false);
        assert_eq!(capped["countComplete"],true);assert_eq!(capped["totalMatched"],2);
        assert_eq!(capped["hasMore"],true);assert_eq!(capped["nextOffset"],1);
        let empty=search_file_report(&root.join("Desktop"),"unmatched-unique-file",40).unwrap();
        assert_eq!(empty["entries"].as_array().unwrap().len(),0);assert_eq!(empty["query"],"unmatched-unique-file");
        fs::remove_file(dependencies.join("hidden.js")).unwrap();fs::remove_dir(dependencies).unwrap();
        fs::remove_file(project.join("README.md")).unwrap();fs::remove_dir(project).unwrap();
        fs::remove_dir(root.join("Desktop")).unwrap();fs::remove_dir(root).unwrap();
    }

    #[test]
    fn file_search_counts_all_matches_independently_of_pages_and_filters() {
        let mut random = [0u8;16]; getrandom::fill(&mut random).unwrap();
        let root = std::env::temp_dir().join(format!("workplan-count-{}", random.iter().map(|b|format!("{b:02x}")).collect::<String>()));
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::create_dir_all(root.join(".playwright-cli")).unwrap();
        fs::create_dir_all(root.join(".ssh")).unwrap();
        for index in 0..250 { fs::write(root.join(format!("doc-{index:03}.md")), "fixture").unwrap(); }
        fs::write(root.join("nested").join("guide.PDF"), "fixture").unwrap();
        fs::write(root.join(".playwright-cli").join("trace.yml"), "fixture").unwrap();
        fs::write(root.join(".ssh").join("secret.md"), "fixture").unwrap();
        let first = search_file_report_with_options(&root, "", 40, &LocalFileSearchOptions { kind: Some("file".into()), ..Default::default() }).unwrap();
        assert_eq!(first["totalMatched"],251); assert_eq!(first["counts"]["files"],251);
        assert_eq!(first["counts"]["byExtension"]["md"],250);
        assert_eq!(first["countComplete"],true); assert_eq!(first["entries"].as_array().unwrap().len(),40);
        let second = search_file_report_with_options(&root, "", 40, &LocalFileSearchOptions { kind: Some("file".into()), offset: Some(40), ..Default::default() }).unwrap();
        assert_eq!(second["totalMatched"],251); assert_ne!(first["entries"][0]["path"],second["entries"][0]["path"]);
        assert_eq!(second["nextOffset"],80);
        let summary = search_file_report_with_options(&root, "", 1, &LocalFileSearchOptions { extensions: Some(vec![".MD".into()]), summary_only: Some(true), ..Default::default() }).unwrap();
        assert_eq!(summary["totalMatched"],250); assert_eq!(summary["entries"].as_array().unwrap().len(),0);
        assert_eq!(summary["countComplete"],true); assert_eq!(summary["hasMore"],false);
        let top = search_file_report_with_options(&root, "", 1, &LocalFileSearchOptions { kind: Some("file".into()), recursive: Some(false), ..Default::default() }).unwrap();
        assert_eq!(top["totalMatched"],250); assert_eq!(top["countComplete"],true);
        let generated = search_file_report_with_options(&root, "", 1, &LocalFileSearchOptions { kind: Some("file".into()), include_generated: Some(true), ..Default::default() }).unwrap();
        assert_eq!(generated["totalMatched"],252); assert_eq!(generated["countComplete"],true);
        // All paths are explicit children of the isolated root created above.
        for index in 0..250 { fs::remove_file(root.join(format!("doc-{index:03}.md"))).unwrap(); }
        for (directory, file) in [("nested","guide.PDF"),(".playwright-cli","trace.yml"),(".ssh","secret.md")] {
            fs::remove_file(root.join(directory).join(file)).unwrap(); fs::remove_dir(root.join(directory)).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn blocked_ips_cover_loopback_and_private_ranges() {
        for addr in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.169.254", // cloud metadata endpoint
            "0.0.0.0",
            "100.64.0.1",
            "::ffff:127.0.0.1",
            "::7f00:1",      // IPv4-compatible loopback
            "2002:7f00:1::", // 6to4 embedding 127.0.0.1
            "fec0::1",       // deprecated site-local
            "64:ff9b::7f00:1", // NAT64 embedding 127.0.0.1
        ] {
            assert!(
                is_blocked_ip(addr.parse().unwrap()),
                "expected {addr} to be blocked"
            );
        }
        assert!(!is_blocked_ip("8.8.8.8".parse().unwrap()));
        assert!(is_blocked_ip("::1".parse().unwrap()));
        assert!(is_blocked_ip("::ffff:127.0.0.1".parse().unwrap()));
    }

    #[test]
    fn validate_public_http_url_rejects_local_and_non_http() {
        assert!(validate_public_http_url("http://localhost:8080/x").is_err());
        assert!(validate_public_http_url("http://127.0.0.1/x").is_err());
        assert!(validate_public_http_url("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_public_http_url("file:///etc/passwd").is_err());
        assert!(validate_public_http_url("ftp://example.com").is_err());
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri::plugin::Builder::<tauri::Wry>::new("workplan-locale")
            .js_init_script(locale::initialization_script()).build())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_http::init())
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .invoke_handler({
            let handler: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
            updates::check_update,
            update_download::download_update,
            update_download::cancel_update_download,
            update_download::open_downloaded_update,
            update_download::complete_update_handoff,
            update_download::get_update_install_status,
            set_autostart,
            get_autostart_status,
            get_app_version,
            command_execution::get_command_execution_status,
            command_execution::set_command_execution_enabled,
            command_execution::execute_command,
            command_execution::cancel_command_execution,
            locale::set_app_language,
            get_workspace_root,
            resolve_local_path,
            set_trusted_directories,
            search_local_files,
            read_local_file,
            write_local_file,
            delete_local_file,
            search_web,
            fetch_web_content,
            save_file_to_downloads,
            save_file_via_dialog,
            pick_files_for_read,
            read_selected_text_files,
            read_binary_files,
            open_github,
            open_releases,
            set_close_to_quit,
            get_close_to_quit,
            exit_app,
            device::get_device_key,
            device::reset_device_key,
            local_db::local_db_load,
            local_db::local_db_save,
            local_db::local_db_transfer_begin,
            local_db::local_db_transfer_append,
            local_db::local_db_transfer_commit,
            local_db::local_db_transfer_abort,
            vault_guard::vault_verify_master,
            local_db::local_db_info,
            local_db::local_db_backup,
            local_db::local_db_restore,
            local_db::local_db_open_folder,
            local_db::local_db_recover,
            take_pending_backup_open,
            read_opened_backup,
            revoke_opened_backup
            ];
            move |invoke| {
                let webview = invoke.message.webview_ref();
                if webview.label() != "main" || !webview.url().map(|url| vault_guard::trusted_origin(&url)).unwrap_or(false) {
                    invoke.resolver.reject("Untrusted application command origin");
                    return true;
                }
                handler(invoke)
            }
        });

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let builder = builder
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            for path in args.into_iter().skip(1) {
                let candidate = PathBuf::from(&cwd).join(path);
                queue_opened_backup(app, &candidate.to_string_lossy());
            }
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .setup(|app| {
            for path in std::env::args_os().skip(1) {
                if let Some(path) = path.to_str() { queue_opened_backup(app.handle(), path); }
            }
            match default_workspace_root(app.handle()) {
                Ok(root) => set_workspace_root(root),
                Err(error) => {
                    // Better a logged failure than a silently wrong workspace.
                    eprintln!("[workplan] workspace root unavailable: {error}");
                }
            }
            let labels = locale::tray_labels(locale::system_locale().as_deref());
            let quit = MenuItem::with_id(app, "quit", labels[0], true, None::<&str>)?;
            let show = MenuItem::with_id(app, "show", labels[1], true, None::<&str>)?;
            let notification =
                MenuItem::with_id(app, "notification", labels[2], true, None::<&str>)?;
            let autostart_item =
                MenuItem::with_id(app, "autostart", labels[3], true, None::<&str>)?;
            let about = MenuItem::with_id(app, "about", labels[4], true, None::<&str>)?;
            let update = MenuItem::with_id(app, "update", labels[5], true, None::<&str>)?;
            app.manage(locale::TrayMenuLabels([quit.clone(), show.clone(), notification.clone(), autostart_item.clone(), about.clone(), update.clone()]));
            let menu = Menu::with_items(
                app,
                &[
                    &show,
                    &notification,
                    &autostart_item,
                    &about,
                    &update,
                    &quit,
                ],
            )?;
            let _tray = TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .tooltip("WorkPlan - 任务管理")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "quit" => {
                        app.exit(0);
                    }
                    "show" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    "notification" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.emit("tray-notification-toggle", ());
                        }
                    }
                    "autostart" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.emit("tray-autostart-toggle", ());
                        }
                    }
                    "about" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.emit("tray-open-about", ());
                        }
                    }
                    "update" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.emit("tray-check-update", ());
                        }
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                })
                .build(app)?;
            Ok(())
        });

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        builder
            .build(tauri::generate_context!())
            .expect("error while building tauri application")
            .run(|app_handle, event| {
                #[cfg(target_os = "macos")]
                if let RunEvent::Opened { urls } = &event {
                    for url in urls {
                        if let Ok(path) = url.to_file_path() {
                            queue_opened_backup(app_handle, &path.to_string_lossy());
                        }
                    }
                }
                if let RunEvent::WindowEvent {
                    label,
                    event: WindowEvent::CloseRequested { api, .. },
                    ..
                } = event
                {
                    if label == "main" {
                        if CLOSE_TO_QUIT.load(Ordering::SeqCst) {
                            app_handle.exit(0);
                        } else {
                            api.prevent_close();
                            if let Some(window) = app_handle.get_webview_window("main") {
                                let _ = window.hide();
                            }
                        }
                    }
                }
            });
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    let builder = builder.setup(|app| {
        if let Ok(root) = default_workspace_root(app.handle()) {
            set_workspace_root(root);
        }
        app.handle()
            .plugin(tauri_plugin_mobile_onbackpressed_listener::init())?;
        // Android-only: the plugin has no desktop implementation, so it is registered
        // here rather than alongside the cross-platform plugins above.
        #[cfg(target_os = "android")]
        app.handle().plugin(tauri_plugin_biometric::init())?;
        Ok(())
    });

    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        builder
            .run(tauri::generate_context!())
            .expect("error while running tauri application");
    }
}
