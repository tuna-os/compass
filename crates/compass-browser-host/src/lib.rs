//! Native messaging host prototype for the browser tab extension (#315).
//!
//! ADR-0008 took browser control out of launcher core; ADR-0022 chose option 1
//! — a small host shipped with the launcher, spawned by the browser, relaying
//! to the launcher. This crate is the narrow proof of that transport: the
//! framing, the request/reply set and a binary the browser can spawn by
//! absolute path. It relays tabs the extension pushes to the engine's IPC
//! socket.
//!
//! Browser identity has one source: the `browserId` in the extension's
//! `connect`. The host echoes it in `connected`, refuses tab reports that name
//! another browser and uses that id for every tab it relays. The framing, the
//! handshake and the tab push are the same boundary the browser crosses, minus
//! the Flatpak sandbox; `tests/round_trip.rs` drives the real binary over it.

#![deny(missing_docs)]

pub mod bridge;
pub mod framing;
pub mod manifest;
pub mod protocol;

use std::io::{Read, Write};

use thiserror::Error;

pub use framing::{FramingError, MAX_MESSAGE_BYTES, read_frame, write_frame};
pub use protocol::{HostRequest, HostResponse, PROTOCOL_VERSION, Tab};

/// Anything that can go wrong while serving one connection.
#[derive(Debug, Error)]
pub enum HostError {
    /// A frame was malformed or the stream failed.
    #[error(transparent)]
    Framing(#[from] FramingError),
    /// A frame was not valid JSON for this protocol.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// A sink for one complete native-messaging frame at a time.
///
/// The length prefix, payload and flush must be one critical section: the
/// reply loop and the focus relay share stdout, and a frame split between them
/// would corrupt the browser's stream.
pub trait FrameWriter {
    /// Writes one whole frame.
    ///
    /// # Errors
    ///
    /// A framing or I/O failure.
    fn frame(&mut self, payload: &[u8]) -> Result<(), FramingError>;
}

impl FrameWriter for Vec<u8> {
    fn frame(&mut self, payload: &[u8]) -> Result<(), FramingError> {
        write_frame(self, payload)
    }
}

/// A stdio writer shared with the focus relay thread.
#[derive(Debug, Clone)]
pub struct SharedWriter<W>(pub std::sync::Arc<std::sync::Mutex<W>>);

impl<W: Write> FrameWriter for SharedWriter<W> {
    fn frame(&mut self, payload: &[u8]) -> Result<(), FramingError> {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        write_frame(&mut *guard, payload)
    }
}

/// Serves native messages until the peer closes the stream.
///
/// Each request gets exactly one reply. An unknown version, an empty identity
/// or a malformed request is answered with [`HostResponse::Error`] and the loop
/// continues: one bad message from an extension must not tear down the host for
/// the browser's other extensions. With a bridge, tab pushes are relayed to
/// Compass under the id accepted at handshake.
///
/// # Errors
///
/// A framing or stream failure that makes further replies impossible.
pub fn serve(
    reader: &mut impl Read,
    writer: &mut impl FrameWriter,
    bridge: Option<&bridge::IpcBridge>,
) -> Result<(), HostError> {
    loop {
        let bytes = match read_frame(reader) {
            Ok(bytes) => bytes,
            Err(FramingError::UnexpectedEof) => return Ok(()),
            Err(error) => return Err(HostError::Framing(error)),
        };
        let request = match serde_json::from_slice::<HostRequest>(&bytes) {
            Ok(request) => request,
            Err(error) => {
                let reply = HostResponse::Error {
                    message: format!("not a valid request: {error}"),
                };
                writer.frame(&serde_json::to_vec(&reply)?)?;
                continue;
            }
        };
        let reply = match request {
            HostRequest::Connect {
                version,
                browser_id,
                native_host_name,
            } if version == PROTOCOL_VERSION => {
                let refusal = if browser_id.trim().is_empty() {
                    Some("the browser id must not be empty".to_owned())
                } else if native_host_name.trim().is_empty() {
                    Some("the native host name must not be empty".to_owned())
                } else {
                    bridge.and_then(|bridge| bridge.set_identity(&browser_id).err())
                };
                match refusal {
                    Some(message) => HostResponse::Error { message },
                    None => HostResponse::Connected {
                        version: PROTOCOL_VERSION,
                        browser_id,
                        native_host_name,
                    },
                }
            }
            HostRequest::Connect { version, .. } => HostResponse::Error {
                message: format!(
                    "protocol version {version} is not supported; this host speaks {PROTOCOL_VERSION}"
                ),
            },
            HostRequest::TabsChanged { browser_id, tabs } => match bridge {
                Some(bridge) if bridge.browser_id().as_deref() == Some(browser_id.as_str()) => {
                    match bridge.push_tabs(tabs) {
                        Ok(()) => HostResponse::Ok,
                        Err(message) => HostResponse::Error { message },
                    }
                }
                Some(_) => HostResponse::Error {
                    message: "tab report names a different browser than the handshake".to_owned(),
                },
                None => HostResponse::Error {
                    message: "this host has no Compass connection".to_owned(),
                },
            },
        };
        writer.frame(&serde_json::to_vec(&reply)?)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(request: &HostRequest) -> Vec<u8> {
        let mut framed = Vec::new();
        write_frame(&mut framed, &serde_json::to_vec(request).unwrap()).unwrap();
        framed
    }

    fn connect(browser_id: &str) -> Vec<u8> {
        frame(&HostRequest::Connect {
            version: PROTOCOL_VERSION,
            browser_id: browser_id.into(),
            native_host_name: "org.tunaos.compass.browser".into(),
        })
    }

    fn next_reply(replies: &mut &[u8]) -> HostResponse {
        serde_json::from_slice(&read_frame(replies).unwrap()).unwrap()
    }

    #[test]
    fn a_peer_handshakes_with_its_own_browser_id() {
        let mut input = std::io::Cursor::new(connect("org.chromium.Chromium.abc"));
        let mut output = Vec::new();
        serve(&mut input, &mut output, None).unwrap();
        let mut replies = output.as_slice();
        assert_eq!(
            next_reply(&mut replies),
            HostResponse::Connected {
                version: PROTOCOL_VERSION,
                browser_id: "org.chromium.Chromium.abc".into(),
                native_host_name: "org.tunaos.compass.browser".into(),
            }
        );
    }

    #[test]
    fn a_tab_report_must_name_the_handshake_browser() {
        let mut input = std::io::Cursor::new(
            [
                connect("firefox"),
                frame(&HostRequest::TabsChanged {
                    browser_id: "chromium".into(),
                    tabs: Vec::new(),
                }),
            ]
            .concat(),
        );
        let mut output = Vec::new();
        serve(&mut input, &mut output, None).unwrap();
        let mut replies = output.as_slice();
        assert!(matches!(
            next_reply(&mut replies),
            HostResponse::Connected { .. }
        ));
        assert!(matches!(
            next_reply(&mut replies),
            HostResponse::Error { .. }
        ));
    }

    #[test]
    fn a_bad_version_does_not_kill_the_host() {
        let mut input = std::io::Cursor::new(
            [
                frame(&HostRequest::Connect {
                    version: 99,
                    browser_id: "firefox".into(),
                    native_host_name: "org.tunaos.compass.browser".into(),
                }),
                connect("firefox"),
            ]
            .concat(),
        );
        let mut output = Vec::new();
        serve(&mut input, &mut output, None).unwrap();
        let mut replies = output.as_slice();
        assert!(matches!(
            next_reply(&mut replies),
            HostResponse::Error { .. }
        ));
        assert!(matches!(
            next_reply(&mut replies),
            HostResponse::Connected { .. }
        ));
    }
}
