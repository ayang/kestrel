//! Tiny loopback control channel for a single running Kestrel instance.
//!
//! Only three fixed messages are accepted, so a local process can at most ask
//! Kestrel to show its window, reload, or quit. No data or commands cross this
//! socket.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const PORT: u16 = 47_653;

/// Control-channel port. `KESTREL_IPC_PORT` allows isolated test or portable
/// instances to avoid colliding with the regular single instance.
pub fn port() -> u16 {
    std::env::var("KESTREL_IPC_PORT")
        .ok()
        .and_then(|value| value.trim().parse::<u16>().ok())
        .filter(|port| *port != 0)
        .unwrap_or(PORT)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IpcMessage {
    Show,
    Quit,
    Reload,
}

impl IpcMessage {
    fn as_line(self) -> &'static str {
        match self {
            IpcMessage::Show => "show\n",
            IpcMessage::Quit => "quit\n",
            IpcMessage::Reload => "reload\n",
        }
    }

    fn parse(line: &str) -> Option<Self> {
        match line.trim().to_ascii_lowercase().as_str() {
            "show" => Some(IpcMessage::Show),
            "quit" => Some(IpcMessage::Quit),
            "reload" => Some(IpcMessage::Reload),
            _ => None,
        }
    }
}

/// Try to hand a message to an already running instance.
pub fn send(message: IpcMessage) -> bool {
    let address = format!("127.0.0.1:{}", port());
    let Ok(mut stream) = TcpStream::connect_timeout(
        &address.parse().expect("valid loopback address"),
        Duration::from_millis(150),
    ) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
    stream.write_all(message.as_line().as_bytes()).is_ok()
}

/// Handle for the listener thread.
pub struct Listener {
    pub stop: std::sync::Arc<AtomicBool>,
}

/// Bind the single-instance listener. The callback runs on a background thread.
pub fn start<F>(callback: F) -> std::io::Result<Listener>
where
    F: Fn(IpcMessage) + Send + Sync + 'static,
{
    let listener = TcpListener::bind(("127.0.0.1", port()))?;
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    std::thread::Builder::new()
        .name("kestrel-ipc".into())
        .spawn(move || {
            for incoming in listener.incoming() {
                if thread_stop.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = incoming else {
                    continue;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
                let mut line = String::new();
                if BufReader::new(stream.try_clone().unwrap_or(stream))
                    .read_line(&mut line)
                    .is_ok()
                {
                    if let Some(message) = IpcMessage::parse(&line) {
                        callback(message);
                    }
                }
            }
        })?;
    Ok(Listener { stop })
}
