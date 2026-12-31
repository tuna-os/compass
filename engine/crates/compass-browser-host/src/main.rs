//! The binary the browser spawns by absolute path.
//!
//! Only native messaging is on stdin/stdout; diagnostics go to stderr. The
//! browser reports its tabs with a `tabsChanged` message and the host relays
//! them to Compass; a small thread polls Compass for focus requests and writes
//! them back as `focus` messages.

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use compass_browser_host::bridge::IpcBridge;
use compass_browser_host::identity::BrowserId;
use compass_browser_host::protocol::HostResponse;
use compass_browser_host::{FrameWriter, SharedWriter};

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let bridge = match BrowserId::from_spawn_args(&args)
        .map_err(|error| format!("not spawned by a browser: {error}"))
        .and_then(IpcBridge::new)
    {
        Ok(bridge) => Arc::new(bridge),
        Err(error) => {
            eprintln!("compass-browser-host: {error}");
            std::process::exit(1);
        }
    };

    let stdout = Arc::new(Mutex::new(io::stdout()));
    let relay_bridge = Arc::clone(&bridge);
    let relay_writer = SharedWriter(Arc::clone(&stdout));
    if let Err(error) = std::thread::Builder::new()
        .name("browser-focus-relay".to_owned())
        .spawn(move || {
            let mut writer = relay_writer;
            loop {
                if !relay_bridge.has_reported() {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                match relay_bridge.focus_wait() {
                    Ok(Some(tab_id)) => {
                        let Ok(bytes) = serde_json::to_vec(&HostResponse::Focus { tab_id }) else {
                            continue;
                        };
                        if writer.frame(&bytes).is_err() {
                            return;
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        eprintln!("compass-browser-host: focus poll failed: {error}");
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
            }
        })
    {
        eprintln!("compass-browser-host: no focus relay: {error}");
    }

    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut writer = SharedWriter(stdout);
    let served = compass_browser_host::serve(&mut reader, &mut writer, &bridge);
    // The browser closed the pipe. Tell the engine so its tab list and
    // BrowserExtension capability stop advertising a browser that is gone.
    if let Err(error) = bridge.disconnect() {
        eprintln!("compass-browser-host: could not report the disconnect: {error}");
    }
    if let Err(error) = served {
        eprintln!("compass-browser-host: {error}");
        std::process::exit(1);
    }
}
