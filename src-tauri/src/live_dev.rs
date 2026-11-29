//! Local installed-app frontend development.
//!
//! This module is compiled only with the `live-dev` feature. The normal debug
//! build and every release build continue to load the assets embedded by
//! Tauri. A live-dev build starts this checkout's Vite server, waits until it
//! has positively identified FlagForge AI, then moves the existing main webview
//! onto it. React/CSS edits therefore use Vite HMR without a separate
//! `npm run dev` terminal.

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::Manager;

const LIVE_DEV_ADDRESS: &str = "127.0.0.1:1421";
// Keep this host aligned with `build.devUrl` in tauri.conf.json. Tauri uses
// that exact origin to decide whether IPC is local; navigating to the
// equivalent 127.0.0.1 origin makes every app command look remote and causes
// the capability authority to reject it before the Rust handler runs.
const LIVE_DEV_URL: &str = "http://localhost:1421";
const START_ATTEMPTS: usize = 80;
const START_RETRY: Duration = Duration::from_millis(125);

#[derive(Default)]
struct LiveDevServer {
    child: Mutex<Option<Child>>,
}

fn checkout_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src-tauri has a checkout parent")
        .to_path_buf()
}

fn is_proofstack_response(response: &str) -> bool {
    response.contains("<title>FlagForge AI</title>") && response.contains("src=\"/src/main.tsx\"")
}

fn proofstack_server_ready() -> bool {
    let Ok(address) = LIVE_DEV_ADDRESS.parse::<SocketAddr>() else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_millis(150)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    if stream
        .write_all(b"GET / HTTP/1.0\r\nHost: 127.0.0.1:1421\r\n\r\n")
        .is_err()
    {
        return false;
    }

    let mut response = String::new();
    stream.take(16 * 1024).read_to_string(&mut response).is_ok()
        && is_proofstack_response(&response)
}

fn spawn_vite(root: &Path) -> Result<Child, String> {
    let vite = root.join("node_modules/vite/bin/vite.js");
    if !vite.is_file() {
        return Err(format!(
            "Vite is not installed at {}. Run npm install in the FlagForge AI checkout.",
            vite.display()
        ));
    }
    let node = option_env!("PROOFSTACK_NODE_BINARY")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| {
            ["/opt/homebrew/bin/node", "/usr/local/bin/node"]
                .into_iter()
                .map(PathBuf::from)
                .find(|path| path.is_file())
        })
        .ok_or_else(|| {
            "Node could not be found. Reinstall the live development build from a terminal."
                .to_string()
        })?;

    let log_path = std::env::temp_dir().join("proofstack-live-dev.log");
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|error| format!("Could not open {}: {error}", log_path.display()))?;
    let stderr = log
        .try_clone()
        .map_err(|error| format!("Could not prepare the live-dev log: {error}"))?;

    Command::new(node)
        .arg(vite)
        .args(["--host", "127.0.0.1"])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(stderr))
        .spawn()
        .map_err(|error| format!("Could not start the FlagForge AI Vite server: {error}"))
}

pub fn start(app: &tauri::App) {
    let server = Arc::new(LiveDevServer::default());
    app.manage(server.clone());
    let handle = app.handle().clone();

    std::thread::spawn(move || {
        if !proofstack_server_ready() {
            match spawn_vite(&checkout_root()) {
                Ok(child) => {
                    *server.child.lock().unwrap_or_else(|lock| lock.into_inner()) = Some(child);
                }
                Err(error) => {
                    eprintln!("Live development stayed on bundled assets: {error}");
                    return;
                }
            }
        }

        for _ in 0..START_ATTEMPTS {
            if proofstack_server_ready() {
                let Ok(url) = tauri::Url::parse(LIVE_DEV_URL) else {
                    return;
                };
                if let Some(window) = handle.get_webview_window("main") {
                    if let Err(error) = window.navigate(url) {
                        eprintln!("Live development could not open Vite: {error}");
                    }
                }
                return;
            }
            std::thread::sleep(START_RETRY);
        }

        eprintln!(
            "Live development could not reach {LIVE_DEV_URL}; bundled assets remain visible. See {}/proofstack-live-dev.log.",
            std::env::temp_dir().display()
        );
    });
}

pub fn stop(app: &tauri::AppHandle) {
    let Some(server) = app.try_state::<Arc<LiveDevServer>>() else {
        return;
    };
    let Some(mut child) = server
        .child
        .lock()
        .unwrap_or_else(|lock| lock.into_inner())
        .take()
    else {
        return;
    };
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_only_the_proofstack_vite_page() {
        assert!(is_proofstack_response(
            "HTTP/1.0 200 OK\r\n\r\n<title>FlagForge AI</title><script type=\"module\" src=\"/src/main.tsx\"></script>"
        ));
        assert!(!is_proofstack_response(
            "HTTP/1.0 200 OK\r\n\r\n<title>Another app</title><script type=\"module\" src=\"/src/main.tsx\"></script>"
        ));
    }

    #[test]
    fn live_dev_url_matches_tauri_dev_url() {
        let config_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json");
        let config: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(config_path).expect("Tauri configuration should be present"),
        )
        .expect("Tauri configuration should be valid JSON");
        assert_eq!(
            config
                .get("build")
                .and_then(|build| build.get("devUrl"))
                .and_then(serde_json::Value::as_str),
            Some(LIVE_DEV_URL)
        );
    }
}
