//! Layer-4 Unix domain socket IPC: single-instance trigger channel.
//!
//! A running instance listens on a Unix socket; extra CLI invocations
//! (`open-essential --trigger capture|voice|search|focus`) connect, send one
//! wire command line, wait for an `OK` ack, and exit. This is what lets OS
//! hotkeys (Niri/Hyprland/GNOME/KDE `binds`) drive the app globally without
//! window focus or extra crates: the server uses `tokio::net::UnixListener`
//! and the synchronous client uses `std::os::unix::net::UnixStream`.
//!
//! Non-Unix targets compile against inert stubs so the crate stays buildable.

use std::path::PathBuf;
use std::time::Duration;

use super::default_data_dir;

/// Filename of the single-instance IPC socket.
pub const IPC_SOCKET_FILENAME: &str = "open-essential.sock";

/// Write/read timeout for a trigger round-trip: a healthy local socket
/// answers in microseconds, so 1 s only ever fires on a wedged instance.
pub const IPC_ACK_TIMEOUT: Duration = Duration::from_secs(1);

/// A single semantic trigger delivered over the IPC socket, mirroring the
/// in-app Essential Key hotkeys one-for-one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TriggerCommand {
    /// Essential text capture: screen grab + compact note bar (`Ctrl+N` tap).
    Capture,
    /// Long voice recording toggle (`Ctrl+Shift+R`).
    Voice,
    /// Spotlight search overlay (`Ctrl+K`).
    Search,
    /// Raise and focus the existing window without changing app state.
    Focus,
}

impl TriggerCommand {
    /// Stable lowercase wire token for this command.
    pub fn as_wire(&self) -> &'static str {
        match self {
            TriggerCommand::Capture => "capture",
            TriggerCommand::Voice => "voice",
            TriggerCommand::Search => "search",
            TriggerCommand::Focus => "focus",
        }
    }

    /// Parse a wire token (trimmed, case-insensitive); `None` for unknown values.
    pub fn parse_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "capture" => Some(TriggerCommand::Capture),
            "voice" => Some(TriggerCommand::Voice),
            "search" => Some(TriggerCommand::Search),
            "focus" => Some(TriggerCommand::Focus),
            _ => None,
        }
    }
}

/// Pure, unit-testable socket-path resolver: `$XDG_RUNTIME_DIR/open-essential.sock`
/// when the runtime dir is present and non-empty, falling back to the OS
/// data directory (which also covers Windows/macOS targets).
pub fn resolve_ipc_socket_path(xdg_runtime_dir: Option<PathBuf>, data_dir: PathBuf) -> PathBuf {
    let runtime = xdg_runtime_dir.filter(|path| !path.as_os_str().is_empty());
    runtime.unwrap_or(data_dir).join(IPC_SOCKET_FILENAME)
}

/// Resolve the default IPC socket path from the live environment:
/// `$XDG_RUNTIME_DIR` first, [`default_data_dir`] as fallback.
pub fn default_ipc_socket_path() -> PathBuf {
    resolve_ipc_socket_path(
        std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
        default_data_dir(),
    )
}

#[cfg(unix)]
mod imp {
    use super::{IPC_ACK_TIMEOUT, TriggerCommand};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    /// Synchronous client: connect, write `<command>\n`, wait for an `OK\n`
    /// ack with a 1 s timeout. `Err` means "no instance handled this", so the
    /// caller can boot a fresh window instead of exiting.
    pub fn send_trigger(socket_path: &Path, cmd: TriggerCommand) -> Result<(), String> {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixStream;

        let mut stream = UnixStream::connect(socket_path).map_err(|err| {
            format!(
                "cannot connect to IPC socket '{}': {err}",
                socket_path.display()
            )
        })?;
        stream
            .set_write_timeout(Some(IPC_ACK_TIMEOUT))
            .map_err(|err| format!("cannot set IPC write timeout: {err}"))?;
        stream
            .set_read_timeout(Some(IPC_ACK_TIMEOUT))
            .map_err(|err| format!("cannot set IPC read timeout: {err}"))?;

        stream
            .write_all(cmd.as_wire().as_bytes())
            .and_then(|()| stream.write_all(b"\n"))
            .and_then(|()| stream.flush())
            .map_err(|err| format!("cannot send IPC trigger: {err}"))?;

        let mut ack = String::new();
        BufReader::new(&mut stream)
            .read_line(&mut ack)
            .map_err(|err| format!("cannot read IPC ack: {err}"))?;
        if ack.trim() == "OK" {
            Ok(())
        } else {
            Err(format!(
                "IPC instance rejected trigger with ack '{}'",
                ack.trim()
            ))
        }
    }

    /// The running instance's socket listener. `Drop` removes the socket file
    /// so a subsequent instance never inherits a stale path.
    pub struct IpcServer {
        listener: tokio::net::UnixListener,
        path: PathBuf,
    }

    impl IpcServer {
        /// Bind the listener at `socket_path`, recovering stale sockets: an
        /// existing path that refuses connections is a dead instance's socket
        /// file and is removed first; a path that accepts connections means a
        /// live instance owns the single-instance slot, so binding fails.
        pub async fn bind(socket_path: &Path) -> Result<Self, String> {
            if socket_path.exists() {
                // std::os::unix::fs::PermissionsExt is required for from_mode
                // wherever permissions are set, not only in the first cfg block.
                if std::os::unix::net::UnixStream::connect(socket_path).is_ok() {
                    return Err(format!(
                        "another Open Essential instance is listening on '{}'",
                        socket_path.display()
                    ));
                }
                std::fs::remove_file(socket_path)
                    .map_err(|err| format!("cannot remove stale IPC socket: {err}"))?;
            }
            if let Some(parent) = socket_path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|err| format!("cannot create IPC socket directory: {err}"))?;
            }
            let listener = tokio::net::UnixListener::bind(socket_path)
                .map_err(|err| format!("cannot bind IPC socket: {err}"))?;
            std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o600))
                .map_err(|err| format!("cannot chmod IPC socket: {err}"))?;
            Ok(Self {
                listener,
                path: socket_path.to_path_buf(),
            })
        }

        /// Path this server is listening on.
        pub fn socket_path(&self) -> &Path {
            &self.path
        }

        /// Wait for the next VALID trigger. Each connection is read until it
        /// closes; connections sending unknown or empty wires are answered
        /// `ERR` and skipped (more lines may follow on the same socket), so a
        /// stray client never deadlocks the channel. `None` means the
        /// listener is gone.
        pub async fn accept_next_trigger(&self) -> Option<TriggerCommand> {
            use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

            loop {
                let (stream, _) = self.listener.accept().await.ok()?;
                let mut reader = tokio::io::BufReader::new(stream);
                loop {
                    let mut wire = String::new();
                    let read = reader.read_line(&mut wire).await.ok()?;
                    if read == 0 {
                        break;
                    }
                    let cmd = TriggerCommand::parse_str(wire.trim());
                    let ack: &[u8] = if cmd.is_some() { b"OK\n" } else { b"ERR\n" };
                    if reader.get_mut().write_all(ack).await.is_err() {
                        break;
                    }
                    if let Some(cmd) = cmd {
                        return Some(cmd);
                    }
                }
            }
        }
    }

    impl Drop for IpcServer {
        fn drop(&mut self) {
            // Best effort: a failed unlink leaves a stale socket, which the
            // next instance's bind() refuses or recovers anyway.
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(unix)]
pub use imp::{IpcServer, send_trigger};

#[cfg(not(unix))]
mod imp {
    use super::TriggerCommand;
    use std::path::{Path, PathBuf};

    /// Non-Unix stub: the single-instance channel is Unix-domain sockets only.
    pub fn send_trigger(_socket_path: &Path, _cmd: TriggerCommand) -> Result<(), String> {
        Err("IPC triggers require a Unix-domain socket target".to_owned())
    }

    /// Non-Unix stub: binding always fails so callers fall back to plain launch.
    pub struct IpcServer {
        path: PathBuf,
    }

    impl IpcServer {
        pub async fn bind(socket_path: &Path) -> Result<Self, String> {
            let _ = socket_path;
            Err("IPC sockets are only supported on Unix targets".to_owned())
        }

        pub fn socket_path(&self) -> &Path {
            &self.path
        }

        pub async fn accept_next_trigger(&self) -> Option<TriggerCommand> {
            None
        }
    }
}

#[cfg(not(unix))]
pub use imp::{IpcServer, send_trigger};

#[cfg(test)]
mod tests {
    use super::*;

    fn all_cmds() -> [TriggerCommand; 4] {
        [
            TriggerCommand::Capture,
            TriggerCommand::Voice,
            TriggerCommand::Search,
            TriggerCommand::Focus,
        ]
    }

    #[test]
    fn wire_tokens_round_trip_case_insensitively() {
        for cmd in all_cmds() {
            assert_eq!(TriggerCommand::parse_str(cmd.as_wire()), Some(cmd));
            assert_eq!(
                TriggerCommand::parse_str(&cmd.as_wire().to_uppercase()),
                Some(cmd)
            );
        }
        assert_eq!(TriggerCommand::parse_str("bogus"), None);
        assert_eq!(TriggerCommand::parse_str(""), None);
        assert_eq!(
            TriggerCommand::parse_str("capture ").unwrap(),
            TriggerCommand::Capture
        );
    }

    #[test]
    fn socket_path_prefers_runtime_dir_then_falls_back_to_data_dir() {
        let with_runtime = resolve_ipc_socket_path(
            Some(PathBuf::from("/run/user/1000")),
            PathBuf::from("/data"),
        );
        assert_eq!(
            with_runtime,
            PathBuf::from("/run/user/1000/open-essential.sock")
        );

        let with_empty_runtime =
            resolve_ipc_socket_path(Some(PathBuf::new()), PathBuf::from("/data"));
        assert_eq!(
            with_empty_runtime,
            PathBuf::from("/data/open-essential.sock")
        );

        let fallback = resolve_ipc_socket_path(None, PathBuf::from("/data"));
        assert_eq!(fallback, PathBuf::from("/data/open-essential.sock"));

        let live = default_ipc_socket_path();
        assert!(live.ends_with(IPC_SOCKET_FILENAME));
    }

    #[cfg(unix)]
    fn temp_socket_dir(tag: &str) -> PathBuf {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let dir = std::env::temp_dir().join(format!("oe-ipc-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stale_socket_file_is_removed_and_rebound_with_0600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_socket_dir("stale");
        let path = dir.join(IPC_SOCKET_FILENAME);

        // A std UnixListener leaves its socket file behind on drop, exactly
        // like a crashed instance's wedged socket would.
        let dead = std::os::unix::net::UnixListener::bind(&path).unwrap();
        drop(dead);
        assert!(path.exists());

        let server = IpcServer::bind(&path).await.expect("stale socket recovery");
        assert_eq!(server.socket_path(), path);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "IPC socket must be owner-only");

        drop(server);
        assert!(!path.exists(), "Drop must clean up the socket file");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn live_instance_owns_the_slot_second_bind_fails() {
        let dir = temp_socket_dir("live");
        let path = dir.join(IPC_SOCKET_FILENAME);
        let first = IpcServer::bind(&path).await.unwrap();
        let second = IpcServer::bind(&path).await;
        assert!(second.is_err(), "a live listener must block re-binding");
        drop(first);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn send_trigger_round_trips_over_a_real_socket() {
        let dir = temp_socket_dir("roundtrip");
        let path = dir.join(IPC_SOCKET_FILENAME);
        let server = IpcServer::bind(&path).await.unwrap();

        let client_path = path.clone();
        let sender =
            tokio::task::spawn_blocking(move || send_trigger(&client_path, TriggerCommand::Voice));
        assert_eq!(
            server.accept_next_trigger().await,
            Some(TriggerCommand::Voice)
        );
        sender
            .await
            .unwrap()
            .expect("client must receive the OK ack");

        // With the server gone (socket file removed by Drop) the client must
        // report failure so the caller can boot a fresh instance.
        drop(server);
        assert!(send_trigger(&path, TriggerCommand::Capture).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unknown_wires_get_err_and_do_not_consume_the_next_trigger() {
        let dir = temp_socket_dir("err");
        let path = dir.join(IPC_SOCKET_FILENAME);
        let server = IpcServer::bind(&path).await.unwrap();

        let client = path.clone();
        let sender = tokio::task::spawn_blocking(move || {
            use std::io::{BufRead, BufReader, Write};
            let mut stream = std::os::unix::net::UnixStream::connect(&client).unwrap();
            stream.write_all(b"bogus\n").unwrap();
            stream.flush().unwrap();
            let mut first = String::new();
            BufReader::new(&mut stream).read_line(&mut first).unwrap();
            stream.write_all(b"search\n").unwrap();
            stream.flush().unwrap();
            let mut second = String::new();
            BufReader::new(&mut stream).read_line(&mut second).unwrap();
            (first.trim().to_owned(), second.trim().to_owned())
        });

        assert_eq!(
            server.accept_next_trigger().await,
            Some(TriggerCommand::Search)
        );
        let (first_ack, second_ack) = sender.await.unwrap();
        assert_eq!(first_ack, "ERR");
        assert_eq!(second_ack, "OK");

        drop(server);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
