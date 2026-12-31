//! `compass-client`: the small front door for a key binding (#660).
//!
//! `toggle`, `show`, `hide` and `ping` against a running engine are one frame
//! each way, so they are answered here without loading the launcher. Everything
//! else, including a cold start, is handed to the `compass` installed beside
//! this binary with the arguments unchanged, so its behaviour and messages
//! stay the only ones there are.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::Duration;

use compass_ipc::{Client, Request, Response, SocketPath};

/// The same patience `compass toggle` has with a stuck launcher.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The request and explicit socket, if these arguments are ones answered here.
/// Deliberately exact: any other spelling is for `compass` to judge.
fn fast_path(args: &[OsString]) -> Option<(Request, Option<&OsString>)> {
    let (verb, socket) = match args {
        [verb] => (verb, None),
        [flag, path, verb] | [verb, flag, path] if flag == "--socket" => (verb, Some(path)),
        _ => return None,
    };
    if socket.is_some_and(|path| path.as_encoded_bytes().starts_with(b"-")) {
        return None;
    }
    let request = match verb.to_str()? {
        "toggle" => Request::Toggle,
        "show" => Request::Show,
        "hide" => Request::Hide,
        "ping" => Request::Ping,
        _ => return None,
    };
    Some((request, socket))
}

/// Answers from the running engine, or `None` when there is none to ask. Once a
/// request has been sent this never returns `None`: a `toggle` must not be
/// repeated by the hand-over.
async fn ask(args: &[OsString]) -> Option<Result<(), String>> {
    let (request, flag) = fast_path(args)?;
    if std::env::var_os("COMPASS_ENGINE").is_some_and(|engine| engine != "rust") {
        return None;
    }
    let socket = match flag.cloned().or_else(|| std::env::var_os("COMPASS_SOCKET")) {
        Some(path) if path.is_empty() => return None,
        Some(path) => SocketPath::exact(PathBuf::from(path)),
        None => SocketPath::from_env(),
    };
    let mut client = Client::connect(socket.as_path()).await.ok()?;
    let answer = tokio::time::timeout(TIMEOUT, client.request(request.clone())).await;
    Some(match answer {
        Err(_) => Err(
            "the launcher did not answer within 10 seconds. It may be stuck; if it \
                       stays that way, quit Compass and start it again"
                .to_owned(),
        ),
        Ok(Err(error)) => Err(format!("talking to the engine at {socket}: {error}")),
        Ok(Ok(Response::Error(error))) => Err(format!("the engine refused the request: {error}")),
        Ok(Ok(Response::Pong {
            protocol_version,
            pid,
        })) if request == Request::Ping => {
            println!("engine alive on {socket}: protocol v{protocol_version}, pid {pid}");
            Ok(())
        }
        Ok(Ok(Response::Ack)) if request != Request::Ping => Ok(()),
        Ok(Ok(other)) => Err(format!("the engine answered with an unexpected {other:?}")),
    })
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let answered = match runtime {
        Ok(runtime) => runtime.block_on(ask(&args)),
        Err(_) => None,
    };
    let error = match answered {
        Some(Ok(())) => return ExitCode::SUCCESS,
        Some(Err(error)) => error,
        None => {
            let sibling = std::env::current_exe()
                .ok()
                .map(|exe| exe.with_file_name("compass"))
                .filter(|path| path.exists())
                .unwrap_or_else(|| "compass".into());
            // `exec` only returns when it failed.
            let error = Command::new(&sibling).args(&args).exec();
            format!("running {}: {error}", sibling.display())
        }
    };
    eprintln!("error: {error}");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        /// Property: only one of the four verbs, alone or with `--socket PATH`,
        /// is ever answered here.
        #[test]
        fn only_exact_window_commands_take_the_fast_path(
            words in prop::collection::vec(
                prop::sample::select(vec![
                    "toggle", "show", "hide", "ping", "query", "--socket", "--help", "-v", "/s",
                ]),
                0..5,
            )
        ) {
            let args: Vec<OsString> = words.iter().map(OsString::from).collect();
            let verb = |word: &str| ["toggle", "show", "hide", "ping"].contains(&word);
            let exact = match words.as_slice() {
                [v] => verb(v),
                ["--socket", p, v] | [v, "--socket", p] => verb(v) && !p.starts_with('-'),
                _ => false,
            };
            prop_assert_eq!(fast_path(&args).is_some(), exact);
        }
    }
}
