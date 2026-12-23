use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const LOCK_EX: std::ffi::c_int = 2;
const LOCK_NB: std::ffi::c_int = 4;

const IPC_ACK: &[u8] = b"OK";
const IPC_MODE_APPEND: &[u8] = b"MODE:APPEND";
const IPC_MODE_REPLACE: &[u8] = b"MODE:REPLACE";
const IPC_FILE_PREFIX: &[u8] = b"FILE:";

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

/// Command received from a secondary SparkMPV invocation over the local Unix socket.
pub struct IpcCommand {
    pub replace: bool,
    pub files: Vec<PathBuf>,
}

/// Background Unix domain socket listener that forwards files from new CLI launches.
pub struct IpcServer {
    stop: Arc<AtomicBool>,
    path: PathBuf,
}

impl IpcServer {
    /// Starts the IPC listener unless another live instance already owns the socket.
    /// `on_command` runs immediately on the background socket thread so playback starts
    /// even when the window is minimized, occluded, or on another workspace.
    pub fn start<F>(on_command: F) -> Option<Self>
    where
        F: Fn(IpcCommand) + Send + 'static,
    {
        let dir = ensure_instance_dir()?;
        let path = dir.join("ipc.sock");

        // Do not hijack a live primary instance's socket (e.g. secondary "Open anyway").
        if path.exists() {
            if UnixStream::connect(&path).is_ok() {
                return None;
            }
            let _ = fs::remove_file(&path);
        }

        let listener = UnixListener::bind(&path).ok()?;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));

        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        std::thread::Builder::new()
            .name("spark-instance-ipc".to_owned())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stop_bg.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(mut stream) = stream else {
                        continue;
                    };
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(1500)));
                    if let Some(cmd) = read_ipc_command(&mut stream) {
                        if !cmd.files.is_empty() {
                            on_command(cmd);
                        }
                        let _ = stream.write_all(IPC_ACK);
                        let _ = stream.flush();
                    }
                }
            })
            .ok()?;

        Some(Self { stop, path })
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Unblock listener.incoming() so the background thread exits immediately.
        let _ = UnixStream::connect(&self.path);
        let _ = fs::remove_file(&self.path);
    }
}

fn read_ipc_command(stream: &mut UnixStream) -> Option<IpcCommand> {
    let mut reader = BufReader::new(stream);
    let mut replace = false;
    let mut files = Vec::new();
    let mut buf = Vec::new();

    loop {
        buf.clear();
        let read = reader.read_until(b'\0', &mut buf).ok()?;
        if read == 0 {
            break;
        }
        if buf.last() == Some(&b'\0') {
            buf.pop();
        }
        if buf.is_empty() {
            continue;
        }
        if buf == IPC_MODE_REPLACE {
            replace = true;
        } else if buf == IPC_MODE_APPEND {
            replace = false;
        } else if let Some(raw_path) = buf.strip_prefix(IPC_FILE_PREFIX)
            && !raw_path.is_empty()
        {
            let os = OsString::from_vec(raw_path.to_vec());
            files.push(PathBuf::from(os));
        }
    }

    if files.is_empty() {
        None
    } else {
        Some(IpcCommand { replace, files })
    }
}

/// Forwards CLI media files to an already running SparkMPV instance via Unix socket.
/// Returns `true` only after the running instance acknowledges receipt.
pub fn try_send_files(files: &[PathBuf], append: bool) -> bool {
    if files.is_empty() {
        return false;
    }
    let path = ipc_socket_path();
    let Ok(mut stream) = UnixStream::connect(&path) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1500)));

    let mode = if append {
        IPC_MODE_APPEND
    } else {
        IPC_MODE_REPLACE
    };
    if stream.write_all(mode).is_err() || stream.write_all(b"\0").is_err() {
        return false;
    }
    for file in files {
        if stream.write_all(IPC_FILE_PREFIX).is_err()
            || stream.write_all(file.as_os_str().as_bytes()).is_err()
            || stream.write_all(b"\0").is_err()
        {
            return false;
        }
    }
    if stream.flush().is_err() {
        return false;
    }
    let _ = stream.shutdown(Shutdown::Write);

    let mut ack = [0u8; 2];
    stream.read_exact(&mut ack).is_ok() && &ack == IPC_ACK
}

fn instance_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        PathBuf::from(dir).join("sparkmpv-instances")
    } else {
        let uid = unsafe { geteuid() };
        std::env::temp_dir().join(format!("sparkmpv-instances-{uid}"))
    }
}

fn ensure_instance_dir() -> Option<PathBuf> {
    let dir = instance_dir();
    fs::create_dir_all(&dir).ok()?;
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    Some(dir)
}

pub fn ipc_socket_path() -> PathBuf {
    instance_dir().join("ipc.sock")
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
    let dir = ensure_instance_dir()?;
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
