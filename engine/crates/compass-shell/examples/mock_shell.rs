//! A stand-in for the GNOME Shell extension, for the app's end-to-end test: two
//! windows, and one copy announced every second. Prints each call it is sent.

#[path = "../tests/support/mock.rs"]
#[allow(dead_code)]
mod mock;

use std::time::Duration;

#[tokio::main]
async fn main() -> zbus::Result<()> {
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("a session bus");
    let shell = mock::MockShell::start(&address, mock::MockOptions::default()).await?;
    shell.set_windows(vec![
        mock::MockWindow::new(1, "firefox", "A mock browser window"),
        mock::MockWindow::new(2, "org.gnome.TextEditor", "A mock editor window").focused(),
    ]);
    let mut seen = 0;
    loop {
        shell
            .emit_clipboard_changed(
                b"copied while the app was hidden",
                "text/plain;charset=utf-8",
                "org.gnome.TextEditor",
            )
            .await?;
        let calls = shell.calls();
        for (method, id) in calls.iter().skip(seen) {
            println!("{method} {id}");
        }
        seen = calls.len();
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
