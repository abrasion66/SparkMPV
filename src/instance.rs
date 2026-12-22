use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;

const LOCK_EX: std::ffi::c_int = 2;
const LOCK_NB: std::ffi::c_int = 4;

unsafe extern "C" {
    fn flock(fd: std::ffi::c_int, operation: std::ffi::c_int) -> std::ffi::c_int;
    fn geteuid() -> u32;
}

/// Exclusive advisory lock file held for the lifetime of a running SparkMPV process.
pub struct InstanceLock {
    _file: File,
    path: PathBuf,
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn instance_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        PathBuf::from(dir).join("sparkmpv-instances")
    } else {
        let uid = unsafe { geteuid() };
        std::env::temp_dir().join(format!("sparkmpv-instances-{uid}"))
    }
}

fn try_lock_exclusive(file: &File) -> Result<bool, std::io::Error> {
    let rc = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
    if rc == 0 {
        return Ok(true);
    }
    let err = std::io::Error::last_os_error();
    if err.kind() == std::io::ErrorKind::WouldBlock || err.raw_os_error() == Some(11) {
        Ok(false)
    } else {
        Err(err)
    }
}

/// Returns `true` if another live SparkMPV instance currently holds a lock file.
/// Stale lock files left behind by crashed processes are removed automatically.
pub fn has_running_instance() -> bool {
    let dir = instance_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return false;
    };
    let own_name = format!("{}.lock", std::process::id());
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("lock") {
            continue;
        }
        if path.file_name().and_then(|n| n.to_str()) == Some(own_name.as_str()) {
            continue;
        }
        let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) else {
            continue;
        };
        match try_lock_exclusive(&file) {
            Ok(false) => return true,
            Ok(true) => {
                drop(file);
                let _ = fs::remove_file(&path);
            }
            Err(_) => {}
        }
    }
    false
}

/// Creates and locks a per-PID lock file for the current SparkMPV instance.
pub fn acquire() -> Option<InstanceLock> {
    let dir = instance_dir();
    fs::create_dir_all(&dir).ok()?;
    let pid = std::process::id();
    let path = dir.join(format!("{pid}.lock"));
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(true)
        .open(&path)
        .ok()?;
    if !try_lock_exclusive(&file).ok()? {
        return None;
    }
    let _ = writeln!(file, "{pid}");
    let _ = file.flush();
    Some(InstanceLock { _file: file, path })
}
