//! Single instance (Linux: GApplication with HANDLES_OPEN). The first launch opens a
//! channel (Windows: a named pipe per user; Unix: a socket, for testing on Linux). A
//! later launch (double click on a video, "Open with", the shortcut) sends its argument
//! (or an empty line = "show the window") and exits; the first instance brings its
//! window to the front and plays that file.

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
#[allow(unused_imports)]
use std::io::Write as _;

pub enum Claim {
    /// This is the first instance: messages of later launches arrive here
    Primary(UnboundedReceiver<String>),
    /// The running instance took the argument: this one exits
    Secondary,
}

/// Argument to send: file paths become absolute (the other instance has another working folder)
pub fn message(arg: Option<String>) -> String {
    match arg {
        Some(a) if a.contains("://") => a,
        Some(a) => std::fs::canonicalize(&a)
            .map(|p| strip_verbatim(p.to_string_lossy().to_string()))
            .unwrap_or(a),
        None => String::new(),
    }
}

/// canonicalize on Windows returns `\\?\C:\…`; mpv and the title want `C:\…`
fn strip_verbatim(path: String) -> String {
    path.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(path)
}

pub fn claim(message: &str) -> Claim {
    match imp::claim(message) {
        Ok(claim) => claim,
        Err(e) => {
            // No channel: run as an independent instance
            eprintln!("⚠️ Single instance unavailable: {}", e);
            let (_tx, rx) = unbounded();
            Claim::Primary(rx)
        }
    }
}

fn read_message(mut stream: impl std::io::Read) -> Option<String> {
    let mut text = String::new();
    stream.read_to_string(&mut text).ok()?;
    Some(text.trim().to_string())
}

fn forward(tx: &UnboundedSender<String>, stream: impl std::io::Read) {
    if let Some(text) = read_message(stream) {
        let _ = tx.unbounded_send(text);
    }
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::unix::net::{UnixListener, UnixStream};

    fn socket_path() -> std::path::PathBuf {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        dir.join("mpvg-gpui.sock")
    }

    pub fn claim(message: &str) -> std::io::Result<Claim> {
        let path = socket_path();
        if let Ok(mut stream) = UnixStream::connect(&path) {
            stream.write_all(message.as_bytes())?;
            return Ok(Claim::Secondary);
        }
        // Left over from a launch that crashed
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        let (tx, rx) = unbounded();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                forward(&tx, stream);
            }
        });
        Ok(Claim::Primary(rx))
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::ffi::OsStrExt as _;
    use std::os::windows::io::FromRawHandle as _;
    use winapi::shared::winerror::{ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED};
    use winapi::um::errhandlingapi::GetLastError;
    use winapi::um::handleapi::INVALID_HANDLE_VALUE;
    use winapi::um::namedpipeapi::{ConnectNamedPipe, CreateNamedPipeW};
    use winapi::um::winbase::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };

    fn pipe_name() -> String {
        let user = std::env::var("USERNAME").unwrap_or_default();
        let user: String = user.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        format!(r"\\.\pipe\io.github.m110s.MPVg.{}", user)
    }

    fn create(name: &[u16], first: bool) -> Result<std::fs::File, u32> {
        let flags = PIPE_ACCESS_INBOUND | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                flags,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                0,
                64 * 1024,
                0,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            Err(unsafe { GetLastError() })
        } else {
            Ok(unsafe { std::fs::File::from_raw_handle(handle as _) })
        }
    }

    /// Message to the running instance; the server may be between two connections (PIPE_BUSY): retry
    fn send(name: &str, message: &str) -> std::io::Result<()> {
        // The running instance may bring its window to the front
        unsafe { winapi::um::winuser::AllowSetForegroundWindow(winapi::um::winuser::ASFW_ANY) };
        let mut last = None;
        for _ in 0..40 {
            match std::fs::OpenOptions::new().write(true).open(name) {
                Ok(mut pipe) => return pipe.write_all(message.as_bytes()),
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) || e.kind() == std::io::ErrorKind::NotFound => {
                    last = Some(e);
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| std::io::Error::other("pipe busy")))
    }

    pub fn claim(message: &str) -> std::io::Result<Claim> {
        let name = pipe_name();
        let wide: Vec<u16> = std::ffi::OsStr::new(&name).encode_wide().chain(Some(0)).collect();
        let first = match create(&wide, true) {
            Ok(pipe) => pipe,
            // The pipe exists: the first instance is running
            Err(code) if code == ERROR_ACCESS_DENIED => {
                send(&name, message)?;
                return Ok(Claim::Secondary);
            }
            Err(code) => return Err(std::io::Error::from_raw_os_error(code as i32)),
        };
        let (tx, rx) = unbounded();
        std::thread::spawn(move || {
            let mut pipe = Some(first);
            loop {
                let current = match pipe.take() {
                    Some(p) => p,
                    None => match create(&wide, false) {
                        Ok(p) => p,
                        Err(code) => {
                            eprintln!("⚠️ Single instance pipe: error {}", code);
                            return;
                        }
                    },
                };
                use std::os::windows::io::AsRawHandle as _;
                let connected = unsafe { ConnectNamedPipe(current.as_raw_handle() as _, std::ptr::null_mut()) } != 0
                    || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
                if connected {
                    forward(&tx, &current);
                }
                // Closing the handle ends the connection; the next loop makes a new pipe instance
                drop(current);
            }
        });
        Ok(Claim::Primary(rx))
    }
}
