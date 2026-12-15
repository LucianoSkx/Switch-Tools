use crate::nro::*;
use crate::ops::*;
use crate::runner::*;
use crate::tools::*;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};


pub(crate) const SPLIT_BYTES: u64 = 4294901760; // 4 GiB − 1 (Switch Tools: $SPLITBYTES)
pub(crate) const READ_BYTES: usize = 32768; // Switch Tools: $READBYTES
pub(crate) const MIN_FREE_MB: u64 = 100; // Switch Tools adds +100MB to the size check

pub(crate) static CANCELLED: AtomicBool = AtomicBool::new(false);
pub(crate) static ACTIVE: Mutex<Option<Child>> = Mutex::new(None);

/// Progress sink: `(pct, state text)` pairs drained by the GUI event loop.
pub type ProgressTx = mpsc::Sender<(u32, String)>;


// ---------- app dir resolution (AppImage-aware) ----------

pub(crate) fn app_dir() -> PathBuf {
    if let Ok(p) = std::env::var("APPIMAGE") {
        if let Some(parent) = Path::new(&p).parent() {
            return parent.to_path_buf();
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(crate) fn bin_dir() -> PathBuf {
    app_dir().join("bin")
}

pub(crate) fn find_tool(name: &str) -> Option<PathBuf> {
    let direct = bin_dir().join(name);
    if direct.is_file() {
        return Some(direct);
    }
    None
}

// ---------- gui config (switchtools.json next to the app) ----------

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Config {
    pub usb_on: bool,
    pub usb_sel: usize,
    pub path_sel: usize,
    pub trim: bool,
    pub split_chk: bool,
    pub level_sel: usize,
}

pub(crate) fn config_path() -> PathBuf {
    app_dir().join("switchtools.json")
}

pub fn load_config() -> Option<Config> {
    let text = fs::read_to_string(config_path()).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn save_config(c: &Config) {
    if let Ok(json) = serde_json::to_string_pretty(c) {
        let _ = fs::write(config_path(), json);
    }
}

// ---------- activity log ----------

pub(crate) static LOG_LOCK: Mutex<()> = Mutex::new(());

/// Timestamped `[YYYY-MM-DD HH:MM:SS]` prefix, following libc's local time the
/// same way `local_stamp` does.
pub(crate) fn now_stamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }
}

/// Append one timestamped line to SwitchTools.log next to the executable.
/// Logging must never break an operation, so any I/O error is swallowed.
pub fn app_log(msg: &str) {
    if msg.is_empty() {
        return;
    }
    let _g = LOG_LOCK.lock();
    let path = app_dir().join("SwitchTools.log");
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        for line in msg.lines() {
            let _ = writeln!(f, "[{}] {}", now_stamp(), line.trim());
        }
    }
}

/// Clear the log: each operation starts its own fresh log.
pub fn app_log_reset() {
    let _g = LOG_LOCK.lock();
    let _ = fs::write(app_dir().join("SwitchTools.log"), b"");
}

// ---------- keys ----------

#[derive(Serialize)]
pub struct KeysStatus {
    pub found: bool,
    pub path: Option<String>,
}

pub fn keys_status() -> KeysStatus {
    for name in ["prod.keys", "keys.dat"] {
        let p = bin_dir().join(name);
        if p.is_file() {
            return KeysStatus { found: true, path: Some(p.to_string_lossy().into()) };
        }
    }
    KeysStatus { found: false, path: None }
}

// ---------- free space (statvfs) ----------

pub(crate) fn free_space_mb(path: &Path) -> u64 {
    let c_path = match std::ffi::CString::new(path.to_string_lossy().as_bytes()) {
        Ok(c) => c,
        Err(_) => return 0,
    };
    unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c_path.as_ptr(), &mut s) != 0 {
            return 0;
        }
        (s.f_bavail as u64 * s.f_frsize as u64) / (1024 * 1024)
    }
}



// ---------- USB devices ----------

#[derive(Serialize)]
pub struct UsbDevice {
    pub mountpoint: String,
    pub label: String,
    pub free_mb: u64,
}

pub fn usb_devices() -> Vec<UsbDevice> {
    let mut out = Vec::new();
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(user) = std::env::var("USER") {
        roots.push(PathBuf::from(format!("/run/media/{}", user)));
    }
    roots.push(PathBuf::from("/media"));
    roots.push(PathBuf::from("/mnt"));
    for root in roots {
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    let label = p
                        .file_name()
                        .map(|n| n.to_string_lossy().into())
                        .unwrap_or_else(|| p.to_string_lossy().into());
                    let free_mb = free_space_mb(&p);
                    if free_mb > 0 {
                        out.push(UsbDevice {
                            mountpoint: p.to_string_lossy().into(),
                            label,
                            free_mb,
                        });
                    }
                }
            }
        }
    }
    out
}

// ---------- FAT32 format (Switch Tools launches the guiformat.exe GUI) ----------

/// Device node behind a mountpoint, from /proc/mounts (`\040` = space).
pub(crate) fn device_for_mountpoint(mountpoint: &str) -> Option<String> {
    let mounts = fs::read_to_string("/proc/mounts").ok()?;
    for line in mounts.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 2 && cols[1].replace("\\040", " ") == mountpoint {
            return Some(cols[0].to_string());
        }
    }
    None
}

pub(crate) fn fmt_size(mb: f64) -> String {
    if mb >= 1000.0 {
        format!("{:.2}GB", mb / 1024.0)
    } else {
        format!("{:.2}MB", mb)
    }
}

pub fn generate_titleid() -> String {
    const CHARS: [char; 16] = ['A', 'B', 'C', 'D', 'E', 'F', '1', '2', '3', '4', '5', '6', '7', '8', '9', '0'];
    let mut s = String::from("01");
    for _ in 0..11 {
        let i = rand_index(16);
        s.push(CHARS[i]);
    }
    s.push_str("000");
    s
}

pub(crate) fn rand_index(n: usize) -> usize {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    (nanos as usize) % n
}

// ---------- external tools (plan → run bin/<tool> → discover the output, like SAK) ----------

pub(crate) fn file_size(path: &str) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

pub fn open_url(url: String) -> Result<(), String> {
    if !url.starts_with("https://github.com/LucianoSkx/Switch-Tools") {
        return Err("URL not allowed".into());
    }
    Command::new("xdg-open")
        .arg(&url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn info_text() -> String {
    format!(
        "Switch Tools (Linux port)\nVersion: {}\nMaintained by luciano\n\n\
Built on the SAK (Switch Army Knife) v0.7.14 feature set (original by dezem / https://github.com/dezem/SAK),\n\
ported to a native Rust (egui) portable app for Linux.\n\n\
With \"Switch Tools\" you can easily manage files for your Switch:\n\
- Patch XCI/NSP to lower firmware\n\
- Split / Merge XCI / NSP\n\
- Update XCI/NSP with updates and/or DLCs\n\
- Convert XCI <-> NSP\n\
- Compress XCI -> XCZ / NSP -> NSZ\n\
- Decompress XCZ -> XCI / NSZ -> NSP\n\
- Extract FW from XCI / Extract Savegames\n\
- Create NRO / RetroArch forwarder (installable NSP)\n\
- Format storage (all sizes) to FAT32\n\n\
Thanks goes to:\n\
- dezem for the original SAK (Switch Army Knife)\n\
- The-4n and SciresM for 4NXCI and reNXpack\n\
- The-4n for hacBrewPack / hptnacp\n\
- switchbrew for nx-hbloader\n\
- SciresM for hactool\n\
- Thealexbarney for LibHac\n\
- julesontheroad for NSC_BUILDER\n\
- Ridgecrop Consultants Ltd for FAT32 Format as GUI version\n\
- luciano: Linux port and packaging",
        env!("CARGO_PKG_VERSION")
    )
}

pub fn changelog_text() -> String {
    include_str!("../changelog.txt").to_string()
}
