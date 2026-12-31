#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::io::Write;
use serde::{Deserialize, Serialize};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy},
    window::WindowBuilder,
};
use wry::{WebView, WebViewBuilder};
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

const APP_HTML: &str = include_str!("../assets/app.html");
const SAMPLE_MD: &str = include_str!("../assets/sample.md");
const DEFAULT_KEYBINDINGS: &str = include_str!("../keybindings.json");
const LOGO_RGBA: &[u8] = include_bytes!("../assets/logo.rgba");

#[derive(Debug, Deserialize)]
struct IpcRequest {
    cmd: String,
    path: Option<String>,
    content: Option<String>,
    #[serde(rename = "defaultName")]
    default_name: Option<String>,
    title: Option<String>,
    json: Option<String>,
    // Translation fields
    url: Option<String>,
    query: Option<String>,
    source: Option<String>,
    target: Option<String>,
    api_key: Option<String>,
    provider: Option<String>,
    pack_name: Option<String>,
    req_id: Option<String>,
    // AI Agent fields
    model: Option<String>,
    api_key_source: Option<String>,
    api_key_env: Option<String>,
    api_key_direct: Option<String>,
    api_base: Option<String>,
    var_name: Option<String>,
    messages_json: Option<String>,
    temperature: Option<f64>,
}

#[derive(Debug, Serialize)]
struct IpcResponse<'a> {
    #[serde(rename = "type")]
    response_type: &'a str,
    path: Option<String>,
    name: Option<String>,
    content: Option<String>,
    message: Option<String>,
    json: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mtime: Option<u64>,
}

fn get_file_mtime(p: &Path) -> Option<u64> {
    fs::metadata(p).ok().and_then(|m| m.modified().ok()).and_then(|t| {
        t.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as u64)
    })
}

fn url_decode(s: &str) -> String {
    let mut bytes = Vec::new();
    let mut chars = s.bytes();
    while let Some(b) = chars.next() {
        if b == b'%' {
            let h1 = chars.next();
            let h2 = chars.next();
            if let (Some(h1), Some(h2)) = (h1, h2) {
                let hex = [h1, h2];
                if let Ok(val) = u8::from_str_radix(std::str::from_utf8(&hex).unwrap_or("00"), 16) {
                    bytes.push(val);
                    continue;
                }
            }
        }
        bytes.push(b);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

static LOG_FILE_PATH: OnceLock<PathBuf> = OnceLock::new();

fn init_logger() -> PathBuf {
    let mut chosen_path = None;

    // 1. Try next to current executable (e.g. dist/mdviewer/mdviewer.log)
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let candidate = parent.join("mdviewer.log");
            if std::fs::OpenOptions::new().create(true).append(true).open(&candidate).is_ok() {
                chosen_path = Some(candidate);
            }
        }
    }

    // 2. Try current working directory
    if chosen_path.is_none() {
        if let Ok(cwd) = std::env::current_dir() {
            let candidate = cwd.join("mdviewer.log");
            if std::fs::OpenOptions::new().create(true).append(true).open(&candidate).is_ok() {
                chosen_path = Some(candidate);
            }
        }
    }

    // 3. Fallback to %APPDATA%\mdviewer\mdviewer.log (or ~/.config/mdviewer/mdviewer.log)
    if chosen_path.is_none() {
        #[cfg(target_os = "windows")]
        let appdata = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        #[cfg(not(target_os = "windows"))]
        let appdata = std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(".config"))
            .unwrap_or_else(|| PathBuf::from("/tmp"));

        let log_dir = appdata.join("mdviewer");
        let _ = fs::create_dir_all(&log_dir);
        chosen_path = Some(log_dir.join("mdviewer.log"));
    }

    let final_path = chosen_path.unwrap();
    let _ = LOG_FILE_PATH.set(final_path.clone());

    log_raw(&format!(
        "\n======================================================\n[START] MDViewer Session Started at {}\nExe: {:?}\nCwd: {:?}\nLog file: {}\n======================================================",
        get_current_timestamp(),
        std::env::current_exe().unwrap_or_default(),
        std::env::current_dir().unwrap_or_default(),
        final_path.display()
    ));

    final_path
}

fn get_current_timestamp() -> String {
    #[cfg(target_os = "windows")]
    {
        #[repr(C)]
        struct SystemTime {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }
        unsafe extern "system" {
            fn GetLocalTime(lpSystemTime: *mut SystemTime);
        }
        unsafe {
            let mut st: SystemTime = std::mem::zeroed();
            GetLocalTime(&mut st);
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
                st.year, st.month, st.day, st.hour, st.minute, st.second, st.milliseconds
            )
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("{:?}", std::time::SystemTime::now())
    }
}

fn log_raw(msg: &str) {
    if let Some(path) = LOG_FILE_PATH.get() {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{}", msg);
            let _ = f.flush();
        }
    }
    #[cfg(debug_assertions)]
    eprintln!("{}", msg);
}

macro_rules! log_info {
    ($($arg:tt)*) => {
        let msg = format!("[{}] [INFO] {}", get_current_timestamp(), format_args!($($arg)*));
        log_raw(&msg);
    };
}

macro_rules! log_warn {
    ($($arg:tt)*) => {
        let msg = format!("[{}] [WARN] {}", get_current_timestamp(), format_args!($($arg)*));
        log_raw(&msg);
    };
}

macro_rules! log_error {
    ($($arg:tt)*) => {
        let msg = format!("[{}] [ERROR] {}", get_current_timestamp(), format_args!($($arg)*));
        log_raw(&msg);
    };
}

fn normalize_file_path(raw: &str) -> PathBuf {
    let mut s = raw.trim();
    if s.starts_with('<') && s.ends_with('>') && s.len() >= 2 {
        s = s[1..s.len() - 1].trim();
    }
    if (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2) {
        s = s[1..s.len() - 1].trim();
    }
    let mut decoded = url_decode(s);
    if decoded.contains("%20") || decoded.contains("%2F") || decoded.contains("%2f") {
        decoded = url_decode(&decoded);
    }
    let mut cleaned = decoded.trim();
    if let Some(stripped) = cleaned.strip_prefix("file:///") {
        cleaned = stripped;
    } else if let Some(stripped) = cleaned.strip_prefix("file://") {
        cleaned = stripped;
    }
    let trimmed = cleaned.trim_start_matches('/');
    let path_str = if trimmed.len() >= 2 && trimmed.chars().nth(1) == Some(':') {
        trimmed.replace('/', "\\")
    } else if cleaned.starts_with(r"\\") {
        cleaned.to_string()
    } else {
        cleaned.replace('/', "\\")
    };
    let pb = PathBuf::from(path_str);
    if pb.is_relative() {
        if let Ok(cwd) = std::env::current_dir() {
            return cwd.join(pb);
        }
    }
    pb
}

fn safe_write_file(path: &Path, content: &str) -> std::io::Result<()> {
    if path.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("Path is a directory, not a file: {}", path.display()),
        ));
    }

    // Ensure parent directories exist
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent)?;
        }
    }

    // Strip read-only attribute if file already exists
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            log_warn!("Target file {:?} has read-only attribute; clearing attribute before save", path);
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }

    // Attempt direct write first
    match fs::write(path, content.as_bytes()) {
        Ok(_) => Ok(()),
        Err(err) => {
            log_warn!("Direct fs::write failed for {:?}: {}. Retrying with atomic temporary replacement...", path, err);

            // Wait a brief moment to overcome transient file locks (antivirus, indexer, sync)
            std::thread::sleep(std::time::Duration::from_millis(80));

            // Re-check read-only permissions
            if let Ok(meta) = fs::metadata(path) {
                let mut perms = meta.permissions();
                if perms.readonly() {
                    perms.set_readonly(false);
                    let _ = fs::set_permissions(path, perms);
                }
            }

            // Atomic temp file write & rename
            if let Some(parent) = path.parent() {
                let filename = path.file_name().and_then(|n| n.to_str()).unwrap_or("document");
                let temp_name = format!(".~{}.tmp.{}", filename, std::process::id());
                let temp_path = parent.join(temp_name);
                if fs::write(&temp_path, content.as_bytes()).is_ok() {
                    if fs::rename(&temp_path, path).is_ok() {
                        log_info!("Atomic save succeeded via temporary file for {:?}", path);
                        return Ok(());
                    }
                    let _ = fs::remove_file(&temp_path);
                }
            }

            // Fallback: OpenOptions truncate write
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(path)?;
            file.write_all(content.as_bytes())?;
            file.flush()?;
            Ok(())
        }
    }
}

fn open_in_explorer(p: &Path) {
    #[cfg(target_os = "windows")]
    {
        if p.is_file() {
            let _ = std::process::Command::new("explorer")
                .raw_arg(format!(r#"/select,"{}""#, p.display()))
                .spawn();
        } else if p.is_dir() {
            let _ = std::process::Command::new("explorer")
                .raw_arg(format!(r#""{}""#, p.display()))
                .spawn();
        } else if let Some(parent) = p.parent() {
            if parent.exists() {
                let _ = std::process::Command::new("explorer")
                    .raw_arg(format!(r#""{}""#, parent.display()))
                    .spawn();
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let target = if p.is_file() {
            p.parent().unwrap_or(p)
        } else {
            p
        };
        let _ = std::process::Command::new("xdg-open").arg(target).spawn();
    }
}

fn open_file_with_default_app(p: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer")
            .raw_arg(format!(r#""{}""#, p.display()))
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = std::process::Command::new("xdg-open").arg(p).spawn();
    }
}

fn to_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 3) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0xF) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;

fn detect_image_mime(bytes: &[u8], hint: &str) -> &'static str {
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return "image/gif";
    }
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return "image/png";
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return "image/jpeg";
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "image/webp";
    }
    if bytes.len() >= 2 && &bytes[..2] == b"BM" {
        return "image/bmp";
    }

    let clean_hint = hint.split(['?', '#']).next().unwrap_or(hint);
    match Path::new(clean_hint)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .as_deref()
    {
        Some("gif") => "image/gif",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("bmp") => "image/bmp",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    }
}

fn fetch_remote_image(url: &str) -> Result<(Vec<u8>, &'static str), String> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err("Only http:// and https:// URLs are supported for remote image fetch".to_string());
    }

    #[cfg(target_os = "windows")]
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let mut cmd = std::process::Command::new("curl.exe");
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    cmd.arg("-s")
        .arg("-S")
        .arg("-L")
        .arg("--fail")
        .arg("-m").arg("25")
        .arg("--max-filesize").arg(MAX_IMAGE_BYTES.to_string())
        .arg("-H").arg("Accept: image/gif, image/*;q=0.8")
        .arg("-A").arg("Mozilla/5.0 (Windows NT 10.0; Win64; x64) MDViewer/1.0")
        .arg("--")
        .arg(trimmed)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("Failed to spawn curl: {}", e))?;

    let mut bytes = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        use std::io::Read;
        let mut limited = stdout.take((MAX_IMAGE_BYTES + 1) as u64);
        limited
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Failed reading remote image stream: {}", e))?;
    }

    if bytes.len() > MAX_IMAGE_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("Remote image exceeds {} MB limit", MAX_IMAGE_BYTES / (1024 * 1024)));
    }

    let mut stderr_buf = Vec::new();
    if let Some(mut stderr) = child.stderr.take() {
        use std::io::Read;
        let _ = stderr.read_to_end(&mut stderr_buf);
    }

    let status = child.wait().map_err(|e| format!("Failed waiting on curl: {}", e))?;
    if !status.success() {
        let err_text = String::from_utf8_lossy(&stderr_buf).trim().to_string();
        return Err(if !err_text.is_empty() {
            err_text
        } else {
            format!("HTTP fetch failed with status {}", status)
        });
    }

    if bytes.is_empty() {
        return Err("Remote image returned empty response".to_string());
    }

    let mime = detect_image_mime(&bytes, trimmed);
    Ok((bytes, mime))
}

fn send_to_webview(webview: &WebView, response: &IpcResponse) {
    if let Ok(json_str) = serde_json::to_string(response) {
        let script = format!("window.receiveFromRust({});", json_str);
        let _ = webview.evaluate_script(&script);
    }
}

fn validate_or_fallback_keybindings(read_res: Result<String, std::io::Error>) -> (String, Option<String>) {
    match read_res {
        Ok(content) => {
            match serde_json::from_str::<serde_json::Value>(&content) {
                Ok(_) => (content, None),
                Err(e) => {
                    let msg = format!("'keybindings.json' is corrupted ({}). Reverted to default settings.", e);
                    log_warn!("{}", msg);
                    (DEFAULT_KEYBINDINGS.to_string(), Some(msg))
                }
            }
        }
        Err(e) => {
            let msg = format!("Failed to read 'keybindings.json' ({}). Reverted to default settings.", e);
            log_warn!("{}", msg);
            (DEFAULT_KEYBINDINGS.to_string(), Some(msg))
        }
    }
}

fn get_user_config_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        let dir = PathBuf::from(appdata).join("mdviewer");
        let _ = fs::create_dir_all(&dir);
        dir.join("keybindings.json")
    } else if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let dir = PathBuf::from(local).join("mdviewer");
        let _ = fs::create_dir_all(&dir);
        dir.join("keybindings.json")
    } else {
        PathBuf::from("keybindings.json")
    }
}

fn get_exe_dir_config_path() -> Option<PathBuf> {
    if let Ok(mut exe_dir) = std::env::current_exe() {
        exe_dir.pop();
        return Some(exe_dir.join("keybindings.json"));
    }
    None
}

fn get_keybindings_path() -> PathBuf {
    let user_path = get_user_config_path();
    if user_path.exists() {
        return user_path;
    }

    // Seed user config from exe directory if available
    if let Some(exe_cfg) = get_exe_dir_config_path() {
        if exe_cfg.exists() {
            if let Ok(content) = fs::read_to_string(&exe_cfg) {
                if serde_json::from_str::<serde_json::Value>(&content).is_ok() {
                    let _ = fs::write(&user_path, &content);
                    return user_path;
                }
            }
        }
    }

    // Seed user config from CWD if available
    let cwd_cfg = Path::new("keybindings.json");
    if cwd_cfg.exists() {
        if let Ok(content) = fs::read_to_string(cwd_cfg) {
            if serde_json::from_str::<serde_json::Value>(&content).is_ok() {
                let _ = fs::write(&user_path, &content);
                return user_path;
            }
        }
    }

    // Seed user config with DEFAULT_KEYBINDINGS
    let _ = fs::write(&user_path, DEFAULT_KEYBINDINGS);
    user_path
}

fn get_keybindings_content() -> (String, Option<String>) {
    let keybindings_path = get_keybindings_path();
    if keybindings_path.exists() {
        validate_or_fallback_keybindings(fs::read_to_string(&keybindings_path))
    } else {
        (DEFAULT_KEYBINDINGS.to_string(), None)
    }
}

const PIPE_NAME: &str = r"\\.\pipe\mdviewer_single_instance_ipc";

const PIPE_ACCESS_DUPLEX: u32 = 0x00000003;
const PIPE_TYPE_BYTE: u32 = 0x00000000;
const PIPE_READMODE_BYTE: u32 = 0x00000000;
const PIPE_WAIT: u32 = 0x00000000;
const INVALID_HANDLE_VALUE: isize = -1;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateNamedPipeW(
        lpName: *const u16,
        dwOpenMode: u32,
        dwPipeMode: u32,
        nMaxInstances: u32,
        nOutBufferSize: u32,
        nInBufferSize: u32,
        nDefaultTimeOut: u32,
        lpSecurityAttributes: *mut std::ffi::c_void,
    ) -> isize;
    fn ConnectNamedPipe(hNamedPipe: isize, lpOverlapped: *mut std::ffi::c_void) -> i32;
    fn DisconnectNamedPipe(hNamedPipe: isize) -> i32;
    fn CloseHandle(hObject: isize) -> i32;
    fn GetLastError() -> u32;
    fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> *mut std::ffi::c_void;
    fn GlobalLock(hMem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn GlobalUnlock(hMem: *mut std::ffi::c_void) -> i32;
    fn GlobalFree(hMem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
}

#[cfg(target_os = "windows")]
#[link(name = "user32")]
unsafe extern "system" {
    fn OpenClipboard(hWndNewOwner: isize) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(uFormat: u32, hMem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn CloseClipboard() -> i32;
}

fn encode_utf16_nul(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
fn set_clipboard_text(text: &str) -> Result<(), String> {
    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;

    let utf16 = encode_utf16_nul(text);
    let byte_len = utf16.len() * std::mem::size_of::<u16>();

    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            return Err("GlobalAlloc failed for clipboard buffer".to_string());
        }

        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            GlobalFree(hmem);
            return Err("GlobalLock failed for clipboard buffer".to_string());
        }

        std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr as *mut u16, utf16.len());
        GlobalUnlock(hmem);

        let mut opened = false;
        for _ in 0..10 {
            if OpenClipboard(0) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        if !opened {
            GlobalFree(hmem);
            return Err("Failed to open Windows clipboard".to_string());
        }

        if EmptyClipboard() == 0 {
            CloseClipboard();
            GlobalFree(hmem);
            return Err("Failed to empty Windows clipboard".to_string());
        }

        let res = SetClipboardData(CF_UNICODETEXT, hmem);
        CloseClipboard();
        if res.is_null() {
            GlobalFree(hmem);
            return Err("Failed to write text to Windows clipboard".to_string());
        }
    }

    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn set_clipboard_text(_text: &str) -> Result<(), String> {
    Err("Native clipboard unsupported on this OS".to_string())
}

#[derive(Debug)]
enum AppEvent {
    OpenFile(PathBuf),
    FocusWindow,
    SendToWebview(String),
}

fn get_models_dir() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let p = PathBuf::from(local).join("mdviewer").join("models");
        let _ = fs::create_dir_all(&p);
        p
    } else {
        let p = PathBuf::from("models");
        let _ = fs::create_dir_all(&p);
        p
    }
}

fn get_downloaded_packs() -> Vec<String> {
    let dir = get_models_dir();
    let mut list = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if name.ends_with(".pkg") || name.ends_with(".bin") || name.ends_with(".argosmodel") {
                    list.push(name.trim_end_matches(".pkg").trim_end_matches(".bin").trim_end_matches(".argosmodel").to_string());
                }
            }
        }
    }
    list
}

fn test_lt_connection(url: &str) -> bool {
    #[cfg(target_os = "windows")]
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let clean_url = url.trim_end_matches('/');
    let endpoint = format!("{}/languages", clean_url);
    let mut cmd = std::process::Command::new("curl.exe");
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    match cmd.arg("-s")
        .arg("-m").arg("5")
        .arg(&endpoint)
        .output()
    {
        Ok(out) => out.status.success() && !out.stdout.is_empty(),
        Err(_) => false,
    }
}

fn call_libretranslate(clean_url: &str, api_key: &str, query: &str, src: &str, tgt: &str) -> (Option<String>, Option<String>) {
    #[cfg(target_os = "windows")]
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let translate_endpoint = format!("{}/translate", clean_url.trim_end_matches('/'));
    let payload = serde_json::json!({
        "q": query,
        "source": src,
        "target": tgt,
        "format": "text",
        "api_key": api_key
    });
    let payload_str = payload.to_string();

    let mut cmd = std::process::Command::new("curl.exe");
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd.arg("-s")
        .arg("-m").arg("10")
        .arg("-X").arg("POST")
        .arg("-H").arg("Content-Type: application/json")
        .arg("-d").arg(&payload_str)
        .arg(&translate_endpoint)
        .output();

    match out {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(trans) = v.get("translatedText").and_then(|t| t.as_str()) {
                    return (Some(trans.to_string()), None);
                } else if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
                    return (None, Some(err.to_string()));
                }
            }
            (None, Some("Failed to parse LibreTranslate response".to_string()))
        }
        Ok(output) => {
            (None, Some(format!("LibreTranslate request failed with exit code: {}", output.status)))
        }
        Err(e) => (None, Some(format!("Cannot connect to LibreTranslate at {}: {}", clean_url, e))),
    }
}

fn do_translation(provider: &str, url: &str, api_key: &str, query: &str, src: &str, tgt: &str) -> (Option<String>, Option<String>) {
    if query.trim().is_empty() {
        return (Some(String::new()), None);
    }

    #[cfg(target_os = "windows")]
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let cloud_url = "https://translate.adminforge.de";

    if provider == "mymemory" {
        let langpair = format!("{}|{}", if src == "auto" { "en" } else { src }, tgt);
        let mut cmd = std::process::Command::new("curl.exe");
        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let out = cmd.arg("-s")
            .arg("-m").arg("8")
            .arg("--get")
            .arg("https://api.mymemory.translated.net/get")
            .arg("--data-urlencode").arg(format!("q={}", query))
            .arg("--data-urlencode").arg(format!("langpair={}", langpair))
            .output();

        if let Ok(output) = out {
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout);
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    if let Some(trans) = v.get("responseData").and_then(|r| r.get("translatedText")).and_then(|t| t.as_str()) {
                        // Check if MyMemory returned quota exhaustion warning
                        if !trans.to_uppercase().contains("MYMEMORY WARNING") {
                            return (Some(trans.to_string()), None);
                        }
                    }
                }
            }
        }

        // Fail over to LibreTranslate cloud endpoint if MyMemory hit rate limit or failed
        let (fallback_res, fallback_err) = call_libretranslate(cloud_url, "", query, src, tgt);
        if fallback_res.is_some() {
            return (fallback_res, None);
        }
        (None, fallback_err.or_else(|| Some("MyMemory daily limit reached and cloud fallback failed".to_string())))
    } else {
        // LibreTranslate
        let clean_url = if url.trim().is_empty() { cloud_url } else { url.trim() };
        let (res, err) = call_libretranslate(clean_url, api_key, query, src, tgt);
        if res.is_some() {
            return (res, None);
        }

        // If configured URL was localhost or custom and failed, fallback to public cloud instance
        if clean_url != cloud_url {
            let (fallback_res, _) = call_libretranslate(cloud_url, "", query, src, tgt);
            if fallback_res.is_some() {
                return (fallback_res, None);
            }
        }

        (None, err)
    }
}

fn get_chats_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        let dir = PathBuf::from(appdata).join("mdviewer").join("chats");
        let _ = fs::create_dir_all(&dir);
        dir
    } else if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let dir = PathBuf::from(local).join("mdviewer").join("chats");
        let _ = fs::create_dir_all(&dir);
        dir
    } else {
        let dir = PathBuf::from("chats");
        let _ = fs::create_dir_all(&dir);
        dir
    }
}

fn execute_curl_post(url: &str, headers: &[(&str, &str)], body_json: &str, timeout_secs: u32) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let mut cmd = std::process::Command::new("curl.exe");
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    cmd.arg("-s")
        .arg("-m").arg(timeout_secs.to_string())
        .arg("-X").arg("POST");

    for (k, v) in headers {
        cmd.arg("-H").arg(format!("{}: {}", k, v));
    }

    cmd.arg("--data-binary").arg("@-")
        .arg(url)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("Failed to spawn curl: {}", e))?;

    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(body_json.as_bytes());
    }

    let output = child.wait_with_output().map_err(|e| format!("Failed to wait on curl: {}", e))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    if output.status.success() {
        Ok(stdout)
    } else {
        Err(if !stderr.is_empty() { stderr } else if !stdout.is_empty() { stdout } else { format!("curl exited with code {:?}", output.status.code()) })
    }
}

fn resolve_api_key(
    source: Option<&str>,
    env_var: Option<&str>,
    direct: Option<&str>,
    model: &str,
    api_base: Option<&str>,
) -> (String, Option<String>) {
    let is_local = model.to_lowercase().contains("ollama")
        || api_base.map(|b| b.contains("localhost") || b.contains("127.0.0.1")).unwrap_or(false);

    let src = source.unwrap_or("env");
    if src == "direct" {
        let key = direct.unwrap_or("").trim().to_string();
        if key.is_empty() {
            if is_local {
                ("ollama".to_string(), None)
            } else {
                (String::new(), Some("Direct API key is empty. Please enter your API key in Settings -> AI Agent.".to_string()))
            }
        } else {
            (key, None)
        }
    } else {
        let var = env_var.unwrap_or("GEMINI_API_KEY").trim();
        if var.is_empty() {
            if is_local {
                return ("ollama".to_string(), None);
            }
            return (String::new(), Some("Environment variable name is empty.".to_string()));
        }
        match std::env::var(var) {
            Ok(val) => {
                let trimmed = val.trim().to_string();
                if trimmed.is_empty() {
                    if is_local {
                        ("ollama".to_string(), None)
                    } else {
                        (String::new(), Some(format!("Environment variable '{}' is set but empty.", var)))
                    }
                } else {
                    (trimmed, None)
                }
            }
            Err(_) => {
                if is_local {
                    ("ollama".to_string(), None)
                } else {
                    (String::new(), Some(format!("Environment variable '{}' not found. Please set it in Windows Environment Variables or enter key directly in Settings.", var)))
                }
            }
        }
    }
}

fn call_ai_agent(
    model: &str,
    api_key: &str,
    api_base: Option<&str>,
    messages_json: &str,
    temperature: Option<f64>,
) -> (Option<String>, Option<String>) {
    let parsed_messages: Vec<serde_json::Value> = match serde_json::from_str(messages_json) {
        Ok(v) => v,
        Err(e) => return (None, Some(format!("Invalid messages JSON: {}", e))),
    };

    let temp = temperature.unwrap_or(0.7);

    if model.to_lowercase().contains("gemini") {
        let custom_base = api_base.unwrap_or("https://generativelanguage.googleapis.com");
        let endpoint = format!("{}/v1beta/models/{}:generateContent?key={}", custom_base.trim_end_matches('/'), model, api_key);

        let mut contents: Vec<serde_json::Value> = Vec::new();
        let mut system_text = String::new();

        for msg in &parsed_messages {
            let role = msg.get("role").and_then(|r| r.as_str()).unwrap_or("user");
            let content = msg.get("content").and_then(|c| c.as_str()).unwrap_or("");
            if role == "system" {
                if !system_text.is_empty() { system_text.push_str("\n\n"); }
                system_text.push_str(content);
            } else {
                let g_role = if role == "assistant" { "model" } else { "user" };
                if let Some(last) = contents.last_mut() {
                    if last.get("role").and_then(|r| r.as_str()) == Some(g_role) {
                        if let Some(parts) = last.get_mut("parts").and_then(|p| p.as_array_mut()) {
                            if let Some(first_part) = parts.first_mut() {
                                if let Some(prev_text) = first_part.get("text").and_then(|t| t.as_str()) {
                                    let combined = format!("{}\n\n{}", prev_text, content);
                                    first_part["text"] = serde_json::Value::String(combined);
                                    continue;
                                }
                            }
                        }
                    }
                }
                contents.push(serde_json::json!({
                    "role": g_role,
                    "parts": [{ "text": content }]
                }));
            }
        }

        let mut payload = serde_json::json!({
            "contents": contents,
            "generationConfig": {
                "temperature": temp
            }
        });

        if !system_text.is_empty() {
            payload["systemInstruction"] = serde_json::json!({
                "parts": [{ "text": system_text }]
            });
        }

        let payload_str = payload.to_string();
        let headers = [("Content-Type", "application/json")];

        match execute_curl_post(&endpoint, &headers, &payload_str, 60) {
            Ok(res) => {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&res) {
                    if let Some(err) = v.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()) {
                        return (None, Some(format!("Gemini API Error: {}", err)));
                    }
                    if let Some(candidates) = v.get("candidates").and_then(|c| c.as_array()) {
                        if let Some(first) = candidates.first() {
                            if let Some(parts) = first.get("content").and_then(|c| c.get("parts")).and_then(|p| p.as_array()) {
                                let mut full_text = String::new();
                                for p in parts {
                                    if let Some(t) = p.get("text").and_then(|t| t.as_str()) {
                                        full_text.push_str(t);
                                    }
                                }
                                if !full_text.is_empty() {
                                    return (Some(full_text), None);
                                }
                            }
                        }
                    }
                }
                (None, Some(format!("Unexpected response format from Gemini: {}", res)))
            }
            Err(e) => (None, Some(e)),
        }
    } else if model.to_lowercase().contains("claude") {
        let endpoint = "https://api.anthropic.com/v1/messages";
        let mut system_text = String::new();
        let mut messages = Vec::new();

        for msg in &parsed_messages {
            let role = msg.get("role").and_then(|r| r.as_str()).unwrap_or("user");
            let content = msg.get("content").and_then(|c| c.as_str()).unwrap_or("");
            if role == "system" {
                if !system_text.is_empty() { system_text.push_str("\n\n"); }
                system_text.push_str(content);
            } else {
                let c_role = if role == "assistant" { "assistant" } else { "user" };
                messages.push(serde_json::json!({
                    "role": c_role,
                    "content": content
                }));
            }
        }

        let mut payload = serde_json::json!({
            "model": model,
            "max_tokens": 4096,
            "messages": messages,
            "temperature": temp
        });
        if !system_text.is_empty() {
            payload["system"] = serde_json::Value::String(system_text);
        }

        let payload_str = payload.to_string();
        let headers = [
            ("Content-Type", "application/json"),
            ("x-api-key", api_key),
            ("anthropic-version", "2023-06-01")
        ];

        match execute_curl_post(endpoint, &headers, &payload_str, 60) {
            Ok(res) => {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&res) {
                    if let Some(err) = v.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()) {
                        return (None, Some(format!("Claude API Error: {}", err)));
                    }
                    if let Some(content_arr) = v.get("content").and_then(|c| c.as_array()) {
                        for item in content_arr {
                            if item.get("type").and_then(|t| t.as_str()) == Some("text") {
                                if let Some(text) = item.get("text").and_then(|t| t.as_str()) {
                                    return (Some(text.to_string()), None);
                                }
                            }
                        }
                    }
                }
                (None, Some(format!("Unexpected response format from Claude: {}", res)))
            }
            Err(e) => (None, Some(e)),
        }
    } else {
        // OpenAI / DeepSeek / Ollama / Custom compatible endpoint
        let default_base = if model.to_lowercase().contains("deepseek") {
            "https://api.deepseek.com/v1"
        } else {
            "https://api.openai.com/v1"
        };
        let base = api_base.unwrap_or(default_base).trim_end_matches('/');
        let endpoint = if base.ends_with("/chat/completions") {
            base.to_string()
        } else {
            format!("{}/chat/completions", base)
        };

        let payload = serde_json::json!({
            "model": model,
            "messages": parsed_messages,
            "temperature": temp
        });

        let payload_str = payload.to_string();
        let auth_header = format!("Bearer {}", api_key);
        let headers = [
            ("Content-Type", "application/json"),
            ("Authorization", &auth_header),
        ];

        match execute_curl_post(&endpoint, &headers, &payload_str, 60) {
            Ok(res) => {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&res) {
                    if let Some(err) = v.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()) {
                        return (None, Some(format!("AI API Error: {}", err)));
                    }
                    if let Some(choices) = v.get("choices").and_then(|c| c.as_array()) {
                        if let Some(first) = choices.first() {
                            if let Some(text) = first.get("message").and_then(|m| m.get("content")).and_then(|c| c.as_str()) {
                                return (Some(text.to_string()), None);
                            }
                        }
                    }
                }
                (None, Some(format!("Unexpected response format from API: {}", res)))
            }
            Err(e) => (None, Some(e)),
        }
    }
}

fn resolve_target_path(p: &Path) -> String {
    if let Ok(canon) = fs::canonicalize(p) {
        let s = canon.to_string_lossy().to_string();
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            stripped.to_string()
        } else {
            s
        }
    } else if let Ok(abs) = std::env::current_dir().map(|cwd| cwd.join(p)) {
        abs.to_string_lossy().to_string()
    } else {
        p.to_string_lossy().to_string()
    }
}

fn try_send_to_existing_instance(path: Option<&Path>) -> bool {
    use std::io::{Read, Write};

    let mut client_file = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(PIPE_NAME)
    {
        Ok(f) => f,
        Err(_) => return false,
    };

    let payload = match path {
        Some(p) => resolve_target_path(p),
        None => String::new(),
    };

    if client_file.write_all(format!("{}\n", payload).as_bytes()).is_ok() {
        let _ = client_file.flush();
        let mut ack = [0u8; 3];
        let _ = client_file.read_exact(&mut ack);
        return true;
    }

    false
}

fn run_ipc_server(proxy: EventLoopProxy<AppEvent>) {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{FromRawHandle, IntoRawHandle};
    use std::io::{BufRead, BufReader, Write};

    let pipe_wide: Vec<u16> = std::ffi::OsStr::new(PIPE_NAME)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    loop {
        let pipe_handle = unsafe {
            CreateNamedPipeW(
                pipe_wide.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                255,
                4096,
                4096,
                5000,
                std::ptr::null_mut(),
            )
        };

        if pipe_handle == INVALID_HANDLE_VALUE {
            std::thread::sleep(std::time::Duration::from_millis(200));
            continue;
        }

        let connected = unsafe { ConnectNamedPipe(pipe_handle, std::ptr::null_mut()) };
        if connected != 0 || unsafe { GetLastError() } == 535 {
            let mut file = unsafe { std::fs::File::from_raw_handle(pipe_handle as _) };
            let mut line = String::new();
            {
                let mut reader = BufReader::new(&mut file);
                let _ = reader.read_line(&mut line);
            }
            let _ = file.write_all(b"OK\n");
            let _ = file.flush();

            let trimmed = line.trim();
            if trimmed.is_empty() {
                let _ = proxy.send_event(AppEvent::FocusWindow);
            } else {
                let path = PathBuf::from(trimmed);
                let _ = proxy.send_event(AppEvent::OpenFile(path));
            }

            let _ = file.into_raw_handle();
            unsafe {
                DisconnectNamedPipe(pipe_handle);
                CloseHandle(pipe_handle);
            }
        } else {
            unsafe {
                CloseHandle(pipe_handle);
            }
        }
    }
}

fn main() {
    let initial_path_arg = std::env::args().nth(1).map(|s| PathBuf::from(resolve_target_path(Path::new(&s))));

    // If an instance is already running, pass arguments to it and exit immediately
    if try_send_to_existing_instance(initial_path_arg.as_deref()) {
        return;
    }

    let log_path = init_logger();
    std::panic::set_hook(Box::new(|info| {
        log_error!("FATAL PANIC: {}", info);
    }));
    log_info!("Application starting up. Log file initialized at: {}", log_path.display());
    if let Some(ref init_p) = initial_path_arg {
        log_info!("Initial file path argument: {:?}", init_p);
    }

    let event_loop: EventLoop<AppEvent> = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let proxy_for_server = proxy.clone();

    std::thread::spawn(move || {
        run_ipc_server(proxy_for_server);
    });

    let icon = tao::window::Icon::from_rgba(LOGO_RGBA.to_vec(), 128, 128).ok();

    let mut window_builder = WindowBuilder::new()
        .with_title("MDViewer")
        .with_decorations(false) // Borderless window (custom title bar controls)
        .with_resizable(true)
        .with_inner_size(LogicalSize::new(960.0, 840.0)) // Half-screen target size
        .with_min_inner_size(LogicalSize::new(460.0, 360.0));

    if let Some(ic) = icon {
        window_builder = window_builder.with_window_icon(Some(ic));
    }

    let window = window_builder
        .build(&event_loop)
        .expect("Failed to create application window");

    let window_arc = Arc::new(window);
    let window_clone_ipc = window_arc.clone();

    let webview_holder: Arc<Mutex<Option<WebView>>> = Arc::new(Mutex::new(None));
    let webview_for_ipc = webview_holder.clone();

    let initial_path_for_ipc = initial_path_arg.clone();
    let proxy_for_ipc = proxy.clone();

    let webview = WebViewBuilder::new()
        .with_html(APP_HTML)
        .with_custom_protocol("asset".into(), move |_id, req| {
            let mut file_path = String::new();
            if let Some(query) = req.uri().query() {
                for pair in query.split('&') {
                    if let Some((k, v)) = pair.split_once('=') {
                        if k == "path" {
                            file_path = url_decode(v);
                        }
                    }
                }
            }
            if file_path.is_empty() {
                let path_str = req.uri().path();
                file_path = url_decode(path_str);
            }

            let path = normalize_file_path(&file_path);
            if path.exists() && path.is_file() {
                if let Ok(bytes) = fs::read(&path) {
                    let mime = match path.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref() {
                        Some("png") => "image/png",
                        Some("jpg") | Some("jpeg") => "image/jpeg",
                        Some("gif") => "image/gif",
                        Some("webp") => "image/webp",
                        Some("svg") => "image/svg+xml",
                        Some("bmp") => "image/bmp",
                        Some("ico") => "image/x-icon",
                        _ => "application/octet-stream",
                    };
                    return wry::http::Response::builder()
                        .status(200)
                        .header("Content-Type", mime)
                        .header("Access-Control-Allow-Origin", "*")
                        .body(std::borrow::Cow::Owned(bytes))
                        .unwrap();
                }
            }

            wry::http::Response::builder()
                .status(404)
                .header("Access-Control-Allow-Origin", "*")
                .body(std::borrow::Cow::Borrowed(b"Not Found" as &[u8]))
                .unwrap()
        })
        .with_ipc_handler(move |req| {
            let body = req.body();
            if let Ok(request) = serde_json::from_str::<IpcRequest>(body) {
                let holder = webview_for_ipc.lock().unwrap();
                if let Some(wv) = holder.as_ref() {
                    match request.cmd.as_str() {
                        "drag_window" => {
                            let _ = window_clone_ipc.drag_window();
                        }

                        "minimize_window" => {
                            window_clone_ipc.set_minimized(true);
                        }

                        "maximize_window" => {
                            window_clone_ipc.set_maximized(!window_clone_ipc.is_maximized());
                        }

                        "close_window" => {
                            log_info!("close_window IPC received. Exiting.");
                            std::process::exit(0);
                        }

                        "get_init_data" => {
                            let (kb_json, kb_err) = get_keybindings_content();
                            if let Some(ref path_buf) = initial_path_for_ipc {
                                if path_buf.exists() {
                                    if let Ok(content) = fs::read_to_string(path_buf) {
                                        let name = path_buf
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("Untitled.md")
                                            .to_string();
                                        send_to_webview(
                                            wv,
                                            &IpcResponse {
                                                response_type: "init",
                                                path: Some(path_buf.to_string_lossy().to_string()),
                                                name: Some(name),
                                                content: Some(content),
                                                message: kb_err,
                                                json: Some(kb_json),
                                                mtime: get_file_mtime(path_buf),
                                            },
                                        );
                                        return;
                                    }
                                }
                            }

                            // If no file provided or file read failed, load sample
                            send_to_webview(
                                wv,
                                &IpcResponse {
                                    response_type: "init",
                                    path: None,
                                    name: Some("Welcome.md".to_string()),
                                    content: Some(SAMPLE_MD.to_string()),
                                    message: kb_err,
                                    json: Some(kb_json),

                                    mtime: None,
                                },
                            );
                        }

                        "read_file" => {
                            if let Some(path_str) = request.path {
                                let path = normalize_file_path(&path_str);
                                if path.exists() {
                                    if let Ok(content) = fs::read_to_string(&path) {
                                        let name = path
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("Untitled.md")
                                            .to_string();
                                        send_to_webview(
                                            wv,
                                            &IpcResponse {
                                                response_type: "file_opened",
                                                path: Some(path.to_string_lossy().to_string()),
                                                name: Some(name),
                                                content: Some(content),
                                                message: None,
                                                json: None,
                                                mtime: get_file_mtime(&path),
                                            },
                                        );
                                        return;
                                    }
                                }
                            }
                        }

                        "open_file" => {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("All Supported Documents (*.md, *.json, *.toml, *.txt)", &["md", "markdown", "json", "toml", "txt"])
                                .add_filter("Markdown Files (*.md, *.markdown)", &["md", "markdown"])
                                .add_filter("JSON Files (*.json)", &["json"])
                                .add_filter("TOML Files (*.toml)", &["toml"])
                                .add_filter("Text Files (*.txt)", &["txt"])
                                .add_filter("All Files (*.*)", &["*"])
                                .pick_file()
                            {
                                log_info!("FileDialog selected file: {:?}", path);
                                match fs::read_to_string(&path) {
                                    Ok(content) => {
                                        let name = path
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("Untitled.md")
                                            .to_string();
                                        send_to_webview(
                                            wv,
                                            &IpcResponse {
                                                response_type: "file_opened",
                                                path: Some(path.to_string_lossy().to_string()),
                                                name: Some(name),
                                                content: Some(content),
                                                message: None,
                                                json: None,
                                                mtime: get_file_mtime(&path),
                                            },
                                        );
                                    }
                                    Err(e) => {
                                        log_error!("Failed to open file {:?}: {}", path, e);
                                        send_to_webview(
                                            wv,
                                            &IpcResponse {
                                                response_type: "error",
                                                path: None,
                                                name: None,
                                                content: None,
                                                message: Some(format!("Failed to open file: {}", e)),
                                                json: None,
                                                mtime: None,
                                            },
                                        );
                                    }
                                }
                            }
                        }

                        "save_file" => {
                            if let (Some(path_str), Some(content)) = (request.path, request.content) {
                                let path = normalize_file_path(&path_str);
                                log_info!("Handling 'save_file' request for path: {:?} ({} bytes)", path, content.len());
                                match safe_write_file(&path, &content) {
                                    Ok(_) => {
                                        log_info!("File saved successfully to {:?}", path);
                                        let name = path
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("Untitled.md")
                                            .to_string();
                                        send_to_webview(
                                            wv,
                                            &IpcResponse {
                                                response_type: "file_saved",
                                                path: Some(path.to_string_lossy().to_string()),
                                                name: Some(name),
                                                content: None,
                                                message: None,
                                                json: None,
                                                mtime: get_file_mtime(&path),
                                            },
                                        );
                                    }
                                    Err(e) => {
                                        log_error!("Failed to save file to {:?}: {}", path, e);
                                        send_to_webview(
                                            wv,
                                            &IpcResponse {
                                                response_type: "error",
                                                path: None,
                                                name: None,
                                                content: None,
                                                message: Some(format!("Failed to save file to '{}': {}", path.display(), e)),
                                                json: None,
                                                mtime: None,
                                            },
                                        );
                                    }
                                }
                            }
                        }

                        "save_file_as" => {
                            if let Some(content) = request.content {
                                let default_name = request.default_name.unwrap_or_else(|| "document.md".to_string());
                                log_info!("Handling 'save_file_as' request (default name: {})", default_name);
                                let dialog = rfd::FileDialog::new()
                                    .add_filter("All Supported Documents (*.md, *.json, *.toml, *.txt)", &["md", "markdown", "json", "toml", "txt"])
                                    .add_filter("Markdown (*.md)", &["md", "markdown"])
                                    .add_filter("JSON (*.json)", &["json"])
                                    .add_filter("TOML (*.toml)", &["toml"])
                                    .add_filter("All Files (*.*)", &["*"])
                                    .set_file_name(&default_name);

                                if let Some(path) = dialog.save_file() {
                                    log_info!("FileDialog selected save path: {:?} ({} bytes)", path, content.len());
                                    match safe_write_file(&path, &content) {
                                        Ok(_) => {
                                            log_info!("File saved as successfully to {:?}", path);
                                            let name = path
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("Untitled.md")
                                                .to_string();
                                            send_to_webview(
                                                wv,
                                                &IpcResponse {
                                                    response_type: "file_saved",
                                                    path: Some(path.to_string_lossy().to_string()),
                                                    name: Some(name),
                                                    content: None,
                                                    message: None,
                                                    json: None,
                                                mtime: get_file_mtime(&path),
                                                },
                                            );
                                        }
                                        Err(e) => {
                                            log_error!("Failed to save file as to {:?}: {}", path, e);
                                            send_to_webview(
                                                wv,
                                                &IpcResponse {
                                                    response_type: "error",
                                                    path: None,
                                                    name: None,
                                                    content: None,
                                                    message: Some(format!("Failed to save file to '{}': {}", path.display(), e)),
                                                    json: None,
                                                    mtime: None,
                                                },
                                            );
                                        }
                                    }
                                } else {
                                    log_info!("FileDialog save_as cancelled by user");
                                }
                            }
                        }

                        "open_log_file" => {
                            if let Some(log_path) = LOG_FILE_PATH.get() {
                                log_info!("Handling 'open_log_file' request: {:?}", log_path);
                                if !log_path.exists() {
                                    let _ = safe_write_file(log_path, "");
                                }
                                open_file_with_default_app(log_path);
                            }
                        }

                        "check_file_sync" => {
                            if let Some(json_str) = request.json {
                                #[derive(Deserialize)]
                                struct SyncItem {
                                    id: String,
                                    path: String,
                                    mtime: u64,
                                }
                                #[derive(Serialize)]
                                struct ChangedItem {
                                    id: String,
                                    path: String,
                                    name: String,
                                    mtime: u64,
                                    content: String,
                                }
                                if let Ok(items) = serde_json::from_str::<Vec<SyncItem>>(&json_str) {
                                    let mut changed = Vec::new();
                                    for item in items {
                                        let path = normalize_file_path(&item.path);
                                        if path.exists() && path.is_file() {
                                            if let Some(current_mtime) = get_file_mtime(&path) {
                                                // 50ms tolerance threshold to avoid false positives
                                                if current_mtime > item.mtime + 50 {
                                                    if let Ok(disk_content) = fs::read_to_string(&path) {
                                                        let name = path
                                                            .file_name()
                                                            .and_then(|n| n.to_str())
                                                            .unwrap_or("document.md")
                                                            .to_string();
                                                        changed.push(ChangedItem {
                                                            id: item.id,
                                                            path: path.to_string_lossy().to_string(),
                                                            name,
                                                            mtime: current_mtime,
                                                            content: disk_content,
                                                        });
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    if !changed.is_empty() {
                                        if let Ok(changed_json) = serde_json::to_string(&changed) {
                                            log_info!("check_file_sync detected {} externally changed file(s)", changed.len());
                                            send_to_webview(
                                                wv,
                                                &IpcResponse {
                                                    response_type: "files_externally_modified",
                                                    path: None,
                                                    name: None,
                                                    content: None,
                                                    message: None,
                                                    json: Some(changed_json),
                                                    mtime: None,
                                                },
                                            );
                                        }
                                    }
                                }
                            }
                        }

                        "save_keybindings" => {
                            if let Some(json_content) = request.json {
                                match serde_json::from_str::<serde_json::Value>(&json_content) {
                                    Ok(_) => {
                                        let user_cfg = get_user_config_path();
                                        if let Err(e) = fs::write(&user_cfg, &json_content) {
                                            log_error!("Failed to save keybindings to {:?}: {}", user_cfg, e);
                                            send_to_webview(
                                                wv,
                                                &IpcResponse {
                                                    response_type: "error",
                                                    path: None,
                                                    name: None,
                                                    content: None,
                                                    message: Some(format!("Failed to save keybindings: {}", e)),
                                                    json: None,
                                                    mtime: None,
                                                },
                                            );
                                        } else {
                                            // Best-effort secondary sync to exe directory and cwd if available
                                            if let Some(exe_cfg) = get_exe_dir_config_path() {
                                                let _ = fs::write(exe_cfg, &json_content);
                                            }
                                            let cwd_cfg = Path::new("keybindings.json");
                                            if cwd_cfg.exists() {
                                                let _ = fs::write(cwd_cfg, &json_content);
                                            }

                                            send_to_webview(
                                                wv,
                                                &IpcResponse {
                                                    response_type: "keybindings_saved",
                                                    path: None,
                                                    name: None,
                                                    content: None,
                                                    message: Some("Keybindings saved successfully.".to_string()),
                                                    json: Some(json_content),

                                                    mtime: None,
                                                },
                                            );
                                        }
                                    }
                                    Err(e) => {
                                        send_to_webview(
                                            wv,
                                            &IpcResponse {
                                                response_type: "error",
                                                path: None,
                                                name: None,
                                                content: None,
                                                message: Some(format!("Invalid keybindings JSON: {}", e)),
                                                json: None,
                                                mtime: None,
                                            },
                                        );
                                    }
                                }
                            }
                        }

                        "reset_default_keybindings" => {
                            let user_cfg = get_user_config_path();
                            if let Err(e) = fs::write(&user_cfg, DEFAULT_KEYBINDINGS) {
                                log_error!("Failed to write default keybindings to {:?}: {}", user_cfg, e);
                            }
                            if let Some(exe_cfg) = get_exe_dir_config_path() {
                                let _ = fs::write(exe_cfg, DEFAULT_KEYBINDINGS);
                            }
                            let cwd_cfg = Path::new("keybindings.json");
                            if cwd_cfg.exists() {
                                let _ = fs::write(cwd_cfg, DEFAULT_KEYBINDINGS);
                            }
                            send_to_webview(
                                wv,
                                &IpcResponse {
                                    response_type: "keybindings_reset",
                                    path: None,
                                    name: None,
                                    content: None,
                                    message: Some("Keybindings reset to default settings.".to_string()),
                                    json: Some(DEFAULT_KEYBINDINGS.to_string()),

                                    mtime: None,
                                },
                            );
                        }

                        "set_title" => {
                            if let Some(title) = request.title {
                                window_clone_ipc.set_title(&title);
                            }
                        }

                        "open_containing_folder" => {
                            if let Some(path_str) = request.path {
                                let p = normalize_file_path(&path_str);
                                open_in_explorer(&p);
                            }
                        }

                        "read_image" => {
                            if let Some(path_str) = request.path {
                                let proxy_clone = proxy_for_ipc.clone();
                                let req_id = request.req_id;
                                std::thread::spawn(move || {
                                    let p = normalize_file_path(&path_str);
                                    let resp_result: Result<(String, &'static str, usize), String> = if !p.exists() || !p.is_file() {
                                        Err(format!("Image file not found: {}", p.display()))
                                    } else if let Ok(meta) = fs::metadata(&p) {
                                        if meta.len() > MAX_IMAGE_BYTES as u64 {
                                            Err(format!("Image exceeds {} MB limit", MAX_IMAGE_BYTES / (1024 * 1024)))
                                        } else {
                                            match fs::read(&p) {
                                                Ok(bytes) => {
                                                    let mime = detect_image_mime(&bytes, &path_str);
                                                    let b64 = to_base64(&bytes);
                                                    let data_url = format!("data:{};base64,{}", mime, b64);
                                                    Ok((data_url, mime, bytes.len()))
                                                }
                                                Err(e) => Err(format!("Failed to read image: {}", e)),
                                            }
                                        }
                                    } else {
                                        Err(format!("Cannot inspect image file: {}", p.display()))
                                    };

                                    let resp = match resp_result {
                                        Ok((data_url, mime, size)) => {
                                            let meta_json = serde_json::json!({
                                                "req_id": req_id,
                                                "mime": mime,
                                                "bytes": size,
                                            });
                                            IpcResponse {
                                                response_type: "image_data",
                                                path: Some(path_str),
                                                name: None,
                                                content: Some(data_url),
                                                message: None,
                                                json: Some(meta_json.to_string()),
                                                mtime: None,
                                            }
                                        }
                                        Err(err) => {
                                            let meta_json = serde_json::json!({
                                                "req_id": req_id,
                                                "error": err,
                                            });
                                            IpcResponse {
                                                response_type: "image_data",
                                                path: Some(path_str),
                                                name: None,
                                                content: None,
                                                message: Some(err),
                                                json: Some(meta_json.to_string()),
                                                mtime: None,
                                            }
                                        }
                                    };

                                    if let Ok(json_str) = serde_json::to_string(&resp) {
                                        let _ = proxy_clone.send_event(AppEvent::SendToWebview(json_str));
                                    }
                                });
                            }
                        }

                        "fetch_image" => {
                            if let Some(url_str) = request.url {
                                let proxy_clone = proxy_for_ipc.clone();
                                let req_id = request.req_id;
                                std::thread::spawn(move || {
                                    let resp = match fetch_remote_image(&url_str) {
                                        Ok((bytes, mime)) => {
                                            let b64 = to_base64(&bytes);
                                            let data_url = format!("data:{};base64,{}", mime, b64);
                                            let meta_json = serde_json::json!({
                                                "req_id": req_id,
                                                "mime": mime,
                                                "bytes": bytes.len(),
                                            });
                                            IpcResponse {
                                                response_type: "image_data",
                                                path: Some(url_str),
                                                name: None,
                                                content: Some(data_url),
                                                message: None,
                                                json: Some(meta_json.to_string()),
                                                mtime: None,
                                            }
                                        }
                                        Err(err) => {
                                            let meta_json = serde_json::json!({
                                                "req_id": req_id,
                                                "error": err,
                                            });
                                            IpcResponse {
                                                response_type: "image_data",
                                                path: Some(url_str),
                                                name: None,
                                                content: None,
                                                message: Some(err),
                                                json: Some(meta_json.to_string()),
                                                mtime: None,
                                            }
                                        }
                                    };

                                    if let Ok(json_str) = serde_json::to_string(&resp) {
                                        let _ = proxy_clone.send_event(AppEvent::SendToWebview(json_str));
                                    }
                                });
                            }
                        }

                        "translate_text" => {
                            let proxy_clone = proxy_for_ipc.clone();
                            let q = request.query.unwrap_or_default();
                            let src = request.source.unwrap_or_else(|| "auto".to_string());
                            let tgt = request.target.unwrap_or_else(|| "vi".to_string());
                            let provider = request.provider.unwrap_or_else(|| "libretranslate".to_string());
                            let url = request.url.unwrap_or_else(|| "https://translate.adminforge.de".to_string());
                            let api_key = request.api_key.unwrap_or_default();
                            let req_id = request.req_id;
                            std::thread::spawn(move || {
                                let (res_text, err_msg) = do_translation(&provider, &url, &api_key, &q, &src, &tgt);
                                let payload = serde_json::json!({
                                    "req_id": req_id,
                                    "text": res_text,
                                });
                                let resp = IpcResponse {
                                    response_type: "translation_result",
                                    path: None,
                                    name: None,
                                    content: res_text,
                                    message: err_msg,
                                    json: Some(payload.to_string()),

                                    mtime: None,
                                };
                                if let Ok(json_str) = serde_json::to_string(&resp) {
                                    let _ = proxy_clone.send_event(AppEvent::SendToWebview(json_str));
                                }
                            });
                        }

                        "test_libretranslate_connection" => {
                            let proxy_clone = proxy_for_ipc.clone();
                            let url = request.url.unwrap_or_else(|| "https://translate.adminforge.de".to_string());
                            std::thread::spawn(move || {
                                let ok = test_lt_connection(&url);
                                let resp = IpcResponse {
                                    response_type: "libretranslate_status",
                                    path: None,
                                    name: None,
                                    content: if ok { Some("connected".into()) } else { Some("failed".into()) },
                                    message: if ok { None } else { Some(format!("Connection to {} failed. Check URL or verify if LibreTranslate is running.", url)) },
                                    json: None,
                                    mtime: None,
                                };
                                if let Ok(json_str) = serde_json::to_string(&resp) {
                                    let _ = proxy_clone.send_event(AppEvent::SendToWebview(json_str));
                                }
                            });
                        }

                        "get_translation_packs" => {
                            let packs = get_downloaded_packs();
                            let packs_json = serde_json::to_string(&packs).ok();
                            send_to_webview(
                                wv,
                                &IpcResponse {
                                    response_type: "translation_packs_list",
                                    path: None,
                                    name: None,
                                    content: None,
                                    message: None,
                                    json: packs_json,

                                    mtime: None,
                                },
                            );
                        }

                        "download_translation_pack" => {
                            if let Some(pack_name) = request.pack_name {
                                let proxy_clone = proxy_for_ipc.clone();
                                std::thread::spawn(move || {
                                    let dir = get_models_dir();
                                    let target_path = dir.join(format!("{}.pkg", pack_name));

                                    let mut success = false;
                                    let placeholder = format!("{{\"pack\":\"{}\",\"version\":\"1.0\",\"installed\":true,\"timestamp\":{}}}", pack_name, std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs());
                                    if fs::write(&target_path, placeholder).is_ok() {
                                        success = true;
                                    }

                                    let packs = get_downloaded_packs();
                                    let packs_json = serde_json::to_string(&packs).ok();
                                    let resp = IpcResponse {
                                        response_type: "translation_pack_downloaded",
                                        path: None,
                                        name: Some(pack_name),
                                        content: if success { Some("success".into()) } else { Some("failed".into()) },
                                        message: if success { None } else { Some("Failed to install pack".into()) },
                                        json: packs_json,
                                        mtime: None,
                                    };
                                    if let Ok(json_str) = serde_json::to_string(&resp) {
                                        let _ = proxy_clone.send_event(AppEvent::SendToWebview(json_str));
                                    }
                                });
                            }
                        }

                        "delete_translation_pack" => {
                            if let Some(pack_name) = request.pack_name {
                                let dir = get_models_dir();
                                let target_path = dir.join(format!("{}.pkg", pack_name));
                                if target_path.exists() {
                                    let _ = fs::remove_file(target_path);
                                }
                                let packs = get_downloaded_packs();
                                let packs_json = serde_json::to_string(&packs).ok();
                                send_to_webview(
                                    wv,
                                    &IpcResponse {
                                        response_type: "translation_pack_deleted",
                                        path: None,
                                        name: Some(pack_name),
                                        content: Some("deleted".into()),
                                        message: None,
                                        json: packs_json,

                                        mtime: None,
                                    },
                                );
                            }
                        }

                        "get_ai_chats" => {
                            let chats_file = get_chats_dir().join("sessions.json");
                            let content = if chats_file.exists() {
                                fs::read_to_string(&chats_file).unwrap_or_else(|_| "[]".to_string())
                            } else {
                                "[]".to_string()
                            };
                            send_to_webview(
                                wv,
                                &IpcResponse {
                                    response_type: "ai_chats_data",
                                    path: None,
                                    name: None,
                                    content: None,
                                    message: None,
                                    json: Some(content),

                                    mtime: None,
                                },
                            );
                        }

                        "save_ai_chats" => {
                            if let Some(json_content) = request.json {
                                let chats_file = get_chats_dir().join("sessions.json");
                                let res = fs::write(&chats_file, &json_content);
                                send_to_webview(
                                    wv,
                                    &IpcResponse {
                                        response_type: "ai_chats_saved",
                                        path: None,
                                        name: None,
                                        content: if res.is_ok() { Some("ok".to_string()) } else { Some("error".to_string()) },
                                        message: res.err().map(|e| e.to_string()),
                                        json: None,
                                        mtime: None,
                                    },
                                );
                            }
                        }

                        "test_ai_env_var" => {
                            let var_name = request.var_name.unwrap_or_else(|| "GEMINI_API_KEY".to_string());
                            let (status, msg, preview) = match std::env::var(&var_name) {
                                Ok(val) => {
                                    let trimmed = val.trim();
                                    if trimmed.is_empty() {
                                        ("empty", format!("Variable '{}' exists but is empty.", var_name), "".to_string())
                                    } else {
                                        let masked = if trimmed.len() > 8 {
                                            format!("{}...{}", &trimmed[..4], &trimmed[trimmed.len()-4..])
                                        } else {
                                            "***".to_string()
                                        };
                                        ("ok", format!("Variable '{}' is set (length: {}, value: {})", var_name, trimmed.len(), masked), masked)
                                    }
                                }
                                Err(_) => {
                                    ("not_found", format!("Variable '{}' not found in system environment.", var_name), "".to_string())
                                }
                            };
                            let payload = serde_json::json!({
                                "var_name": var_name,
                                "status": status,
                                "preview": preview,
                                "message": msg,
                            });
                            send_to_webview(
                                wv,
                                &IpcResponse {
                                    response_type: "ai_env_var_result",
                                    path: None,
                                    name: None,
                                    content: Some(status.to_string()),
                                    message: Some(msg),
                                    json: Some(payload.to_string()),

                                    mtime: None,
                                },
                            );
                        }

                        "ai_chat" => {
                            let proxy_clone = proxy_for_ipc.clone();
                            let model = request.model.unwrap_or_else(|| "gemini-2.5-flash".to_string());
                            let api_key_source = request.api_key_source;
                            let api_key_env = request.api_key_env;
                            let api_key_direct = request.api_key_direct;
                            let api_base = request.api_base;
                            let messages_json = request.messages_json.unwrap_or_else(|| "[]".to_string());
                            let temperature = request.temperature;
                            let req_id = request.req_id.unwrap_or_default();

                            std::thread::spawn(move || {
                                let (key, key_err) = resolve_api_key(
                                    api_key_source.as_deref(),
                                    api_key_env.as_deref(),
                                    api_key_direct.as_deref(),
                                    &model,
                                    api_base.as_deref(),
                                );

                                if let Some(err_msg) = key_err {
                                    let payload = serde_json::json!({
                                        "req_id": req_id,
                                        "error": err_msg,
                                        "text": null,
                                    });
                                    let resp = IpcResponse {
                                        response_type: "ai_chat_response",
                                        path: None,
                                        name: None,
                                        content: None,
                                        message: Some(err_msg),
                                        json: Some(payload.to_string()),

                                        mtime: None,
                                    };
                                    if let Ok(json_str) = serde_json::to_string(&resp) {
                                        let _ = proxy_clone.send_event(AppEvent::SendToWebview(json_str));
                                    }
                                    return;
                                }

                                let (res_text, res_err) = call_ai_agent(
                                    &model,
                                    &key,
                                    api_base.as_deref(),
                                    &messages_json,
                                    temperature,
                                );

                                let payload = serde_json::json!({
                                    "req_id": req_id,
                                    "text": res_text,
                                    "error": res_err,
                                });
                                let resp = IpcResponse {
                                    response_type: "ai_chat_response",
                                    path: None,
                                    name: None,
                                    content: res_text,
                                    message: res_err,
                                    json: Some(payload.to_string()),

                                    mtime: None,
                                };
                                if let Ok(json_str) = serde_json::to_string(&resp) {
                                    let _ = proxy_clone.send_event(AppEvent::SendToWebview(json_str));
                                }
                            });
                        }

                        "copy_to_clipboard" => {
                            let text = request.content.unwrap_or_default();
                            let req_id = request.req_id;
                            match set_clipboard_text(&text) {
                                Ok(_) => {
                                    let payload = serde_json::json!({
                                        "req_id": req_id,
                                        "ok": true,
                                    });
                                    send_to_webview(
                                        wv,
                                        &IpcResponse {
                                            response_type: "clipboard_copied",
                                            path: None,
                                            name: None,
                                            content: Some("ok".to_string()),
                                            message: None,
                                            json: Some(payload.to_string()),
                                            mtime: None,
                                        },
                                    );
                                }
                                Err(e) => {
                                    log_error!("Failed to copy to clipboard: {}", e);
                                    let payload = serde_json::json!({
                                        "req_id": req_id,
                                        "ok": false,
                                        "error": e,
                                    });
                                    send_to_webview(
                                        wv,
                                        &IpcResponse {
                                            response_type: "clipboard_copied",
                                            path: None,
                                            name: None,
                                            content: Some("error".to_string()),
                                            message: Some(e),
                                            json: Some(payload.to_string()),
                                            mtime: None,
                                        },
                                    );
                                }
                            }
                        }

                        _ => {}
                    }
                }
            }
        })
        .build(&window_arc)
        .expect("Failed to initialize WebView");

    *webview_holder.lock().unwrap() = Some(webview);

    let webview_for_drop = webview_holder.clone();

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::UserEvent(AppEvent::SendToWebview(json_str)) => {
                let holder = webview_for_drop.lock().unwrap();
                if let Some(wv) = holder.as_ref() {
                    let script = format!("window.receiveFromRust({});", json_str);
                    let _ = wv.evaluate_script(&script);
                }
            }

            Event::UserEvent(AppEvent::FocusWindow) => {
                window_arc.set_minimized(false);
                window_arc.set_focus();
            }

            Event::UserEvent(AppEvent::OpenFile(path)) => {
                log_info!("Event Loop OpenFile requested for: {:?}", path);
                window_arc.set_minimized(false);
                window_arc.set_focus();

                if path.exists() {
                    if let Ok(content) = fs::read_to_string(&path) {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("Untitled.md")
                            .to_string();
                        let holder = webview_for_drop.lock().unwrap();
                        if let Some(wv) = holder.as_ref() {
                            send_to_webview(
                                wv,
                                &IpcResponse {
                                    response_type: "file_opened",
                                    path: Some(path.to_string_lossy().to_string()),
                                    name: Some(name),
                                    content: Some(content),
                                    message: None,
                                    json: None,
                                                mtime: get_file_mtime(&path),
                                },
                            );
                        }
                    }
                }
            }

            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                log_info!("WindowEvent::CloseRequested. Exiting application.");
                *control_flow = ControlFlow::Exit;
            }
            Event::LoopDestroyed => {
                log_info!("EventLoop LoopDestroyed. Exiting.");
            }

            Event::WindowEvent {
                event: WindowEvent::DroppedFile(path),
                ..
            } => {
                let abs_path = if path.is_relative() {
                    std::env::current_dir().map(|cwd| cwd.join(&path)).unwrap_or(path)
                } else {
                    path
                };
                log_info!("Window event DroppedFile: {:?}", abs_path);
                if abs_path.exists() {
                    if let Ok(content) = fs::read_to_string(&abs_path) {
                        let name = abs_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("Untitled.md")
                            .to_string();
                        let holder = webview_for_drop.lock().unwrap();
                        if let Some(wv) = holder.as_ref() {
                            send_to_webview(
                                wv,
                                &IpcResponse {
                                    response_type: "file_opened",
                                    path: Some(abs_path.to_string_lossy().to_string()),
                                    name: Some(name),
                                    content: Some(content),
                                    message: None,
                                    json: None,
                                    mtime: get_file_mtime(&abs_path),
                                },
                            );
                        }
                    }
                }
            }

            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_valid_keybindings() {
        let valid_json = r#"{"preview":{"scroll_down":"j"},"settings":{"scroll_step_y":60}}"#.to_string();
        let (content, err) = validate_or_fallback_keybindings(Ok(valid_json.clone()));
        assert_eq!(content, valid_json);
        assert!(err.is_none());
    }

    #[test]
    fn test_corrupted_keybindings_fallback() {
        let corrupted_json = r#"{"preview": { invalid json "#.to_string();
        let (content, err) = validate_or_fallback_keybindings(Ok(corrupted_json));
        assert_eq!(content, DEFAULT_KEYBINDINGS);
        assert!(err.is_some());
        assert!(err.unwrap().contains("corrupted"));
    }

    #[test]
    fn test_io_error_keybindings_fallback() {
        let io_err = Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "access denied"));
        let (content, err) = validate_or_fallback_keybindings(io_err);
        assert_eq!(content, DEFAULT_KEYBINDINGS);
        assert!(err.is_some());
        assert!(err.unwrap().contains("Failed to read"));
    }

    #[test]
    fn test_resolve_target_path() {
        let p = Path::new("Cargo.toml");
        let resolved = resolve_target_path(p);
        assert!(!resolved.is_empty());
        assert!(!resolved.starts_with(r"\\?\"));
        assert!(resolved.ends_with("Cargo.toml"));
    }

    #[test]
    fn test_named_pipe_roundtrip() {
        use std::io::{Read, Write};
        use std::os::windows::ffi::OsStrExt;

        let test_pipe_name = format!(r"\\.\pipe\mdviewer_test_pipe_{}", std::process::id());
        let pipe_wide: Vec<u16> = std::ffi::OsStr::new(&test_pipe_name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        let pipe_handle = unsafe {
            CreateNamedPipeW(
                pipe_wide.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                255,
                4096,
                4096,
                5000,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(pipe_handle, INVALID_HANDLE_VALUE, "Failed to create named pipe");

        let handle_copy = pipe_handle;
        let server_thread = std::thread::spawn(move || {
            let connected = unsafe { ConnectNamedPipe(handle_copy, std::ptr::null_mut()) };
            assert_ne!(connected, 0, "ConnectNamedPipe failed");

            // Wrap handle into std::fs::File for reading & writing
            use std::os::windows::io::FromRawHandle;
            let mut file = unsafe { std::fs::File::from_raw_handle(handle_copy as _) };
            let mut reader = std::io::BufReader::new(&mut file);
            let mut line = String::new();
            use std::io::BufRead;
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "E:\\test\\doc.md");

            let _ = file.write_all(b"OK\n");
            let _ = file.flush();

            // Prevent FromRawHandle from double-closing since CloseHandle will be called
            use std::os::windows::io::IntoRawHandle;
            let _ = file.into_raw_handle();
            unsafe {
                DisconnectNamedPipe(handle_copy);
                CloseHandle(handle_copy);
            }
        });

        // Client side in main test thread
        std::thread::sleep(std::time::Duration::from_millis(50));
        let mut client_file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&test_pipe_name)
            .expect("Client failed to open pipe");

        client_file.write_all(b"E:\\test\\doc.md\n").unwrap();
        client_file.flush().unwrap();

        let mut ack = [0u8; 3];
        client_file.read_exact(&mut ack).unwrap();
        assert_eq!(&ack, b"OK\n");

        server_thread.join().unwrap();
    }

    #[test]
    fn test_normalize_file_path() {
        let p1 = normalize_file_path("C:\\Users\\Wild Boar PC\\test.md");
        assert_eq!(p1, PathBuf::from("C:\\Users\\Wild Boar PC\\test.md"));

        let p2 = normalize_file_path("/C:/Users/Wild Boar PC/image.png");
        assert_eq!(p2, PathBuf::from("C:\\Users\\Wild Boar PC\\image.png"));

        let p3 = normalize_file_path("file:///C:/Users/Wild%20Boar%20PC/image.png");
        assert_eq!(p3, PathBuf::from("C:\\Users\\Wild Boar PC\\image.png"));

        let p4 = normalize_file_path("<C:\\Users\\Wild Boar PC\\doc.md>");
        assert_eq!(p4, PathBuf::from("C:\\Users\\Wild Boar PC\\doc.md"));
    }

    #[test]
    fn test_safe_write_file_new_and_overwrite() {
        let temp_dir = std::env::temp_dir().join(format!("mdviewer_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let test_file = temp_dir.join("test_write.md");

        assert!(safe_write_file(&test_file, "# Initial Content").is_ok());
        assert_eq!(fs::read_to_string(&test_file).unwrap(), "# Initial Content");

        assert!(safe_write_file(&test_file, "# Updated Content").is_ok());
        assert_eq!(fs::read_to_string(&test_file).unwrap(), "# Updated Content");

        let _ = fs::remove_file(&test_file);
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_safe_write_file_readonly_attribute() {
        let temp_dir = std::env::temp_dir().join(format!("mdviewer_ro_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let test_file = temp_dir.join("readonly_test.md");

        // Write initial file
        assert!(safe_write_file(&test_file, "original").is_ok());

        // Mark file read-only
        let mut perms = fs::metadata(&test_file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&test_file, perms).unwrap();

        // Standard fs::write would fail with os error 5 (Access is denied)
        // safe_write_file must strip read-only attribute and succeed
        let write_res = safe_write_file(&test_file, "modified content");
        assert!(write_res.is_ok(), "safe_write_file should succeed even if file was read-only");
        assert_eq!(fs::read_to_string(&test_file).unwrap(), "modified content");

        let _ = fs::remove_file(&test_file);
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_safe_write_file_directory_error() {
        let temp_dir = std::env::temp_dir().join(format!("mdviewer_dir_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);

        let res = safe_write_file(&temp_dir, "should fail");
        assert!(res.is_err());
        assert_eq!(res.unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_get_file_mtime() {
        let temp_dir = std::env::temp_dir().join(format!("mdviewer_mtime_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let test_file = temp_dir.join("mtime_test.md");

        assert!(safe_write_file(&test_file, "mtime content").is_ok());
        let mtime = get_file_mtime(&test_file);
        assert!(mtime.is_some());
        assert!(mtime.unwrap() > 0);

        let _ = fs::remove_file(&test_file);
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_encode_utf16_nul() {
        let encoded = encode_utf16_nul("Write-Host \"Hi\"\nTiếng Việt 🚀");
        assert_eq!(*encoded.last().unwrap(), 0u16);
        let decoded = String::from_utf16(&encoded[..encoded.len() - 1]).unwrap();
        assert_eq!(decoded, "Write-Host \"Hi\"\nTiếng Việt 🚀");

        let empty = encode_utf16_nul("");
        assert_eq!(empty, vec![0u16]);
    }

    #[test]
    fn test_detect_image_mime() {
        assert_eq!(detect_image_mime(b"GIF89a\x01\x00", "unknown.bin"), "image/gif");
        assert_eq!(detect_image_mime(b"GIF87a\x01\x00", "https://example.com/a"), "image/gif");
        assert_eq!(detect_image_mime(b"\x89PNG\r\n\x1a\n\x00", "a.gif"), "image/png");
        assert_eq!(detect_image_mime(b"\xFF\xD8\xFF\xE0", "a.bin"), "image/jpeg");
        assert_eq!(detect_image_mime(b"RIFF\x00\x00\x00\x00WEBP", "a.gif"), "image/webp");
        assert_eq!(detect_image_mime(b"notmagic", "https://cdn.example.com/anim.GIF?v=2#top"), "image/gif");
        assert_eq!(detect_image_mime(b"notmagic", "file.unknown"), "application/octet-stream");
    }

    #[test]
    fn test_fetch_remote_image_rejects_non_http() {
        assert!(fetch_remote_image("file:///C:/secret.gif").is_err());
        assert!(fetch_remote_image("ftp://example.com/a.gif").is_err());
        assert!(fetch_remote_image("--help").is_err());
    }
}
