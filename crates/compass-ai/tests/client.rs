//! The client against real local servers: TCP on 127.0.0.1 and a unix
//! socket, both serving canned OpenAI answers.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;

use compass_ai::{AiError, ChatMessage, ChatRequest, Endpoint, Reach, Settings};

const MODELS: &str = r#"{"object":"list","data":[{"id":"qwen3:8b","object":"model"},{"id":"gemma3:4b","object":"model"}]}"#;

fn stream_body(pieces: &[&str]) -> String {
    let mut out = String::new();
    for piece in pieces {
        let chunk = serde_json::json!({"choices": [{"delta": {"content": piece}}]});
        out.push_str(&format!("data: {chunk}\n\n"));
    }
    out.push_str("data: [DONE]\n\n");
    out
}

/// A tiny_http server answering `requests` requests; sends each request's
/// `(url, body)` down the channel.
fn serve(requests: usize) -> (String, mpsc::Receiver<(String, String)>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for _ in 0..requests {
            let Ok(mut request) = server.recv() else {
                return;
            };
            let mut body = String::new();
            request.as_reader().read_to_string(&mut body).unwrap();
            let url = request.url().to_owned();
            tx.send((url.clone(), body)).unwrap();
            let response = match url.as_str() {
                "/v1/models" => tiny_http::Response::from_string(MODELS),
                "/v1/chat/completions" => {
                    tiny_http::Response::from_string(stream_body(&["Hel", "lo, ", "wörld"]))
                        .with_header(
                            "Content-Type: text/event-stream"
                                .parse::<tiny_http::Header>()
                                .unwrap(),
                        )
                }
                _ => tiny_http::Response::from_string(r#"{"error":{"message":"no such model"}}"#)
                    .with_status_code(404),
            };
            request.respond(response).unwrap();
        }
    });
    (format!("http://127.0.0.1:{port}"), rx)
}

use std::io::Read as _;

#[test]
fn models_and_a_streamed_answer_come_from_a_loopback_server() {
    let (base, requests) = serve(2);
    let client =
        compass_ai::Client::new(Endpoint::parse(&base).unwrap(), Reach::LocalOnly).unwrap();
    let models = client.models().unwrap();
    assert_eq!(
        models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["qwen3:8b", "gemma3:4b"]
    );
    let mut pieces = Vec::new();
    let request = ChatRequest::new("gemma3:4b", vec![ChatMessage::user("Say hello")])
        .with_temperature(Some(0.5));
    let answer = client
        .chat(&request, &AtomicBool::new(false), |delta| {
            pieces.push(delta.to_owned());
        })
        .unwrap();
    assert_eq!(answer, "Hello, wörld");
    assert_eq!(pieces, ["Hel", "lo, ", "wörld"]);
    let _ = requests.recv().unwrap();
    let (url, body) = requests.recv().unwrap();
    assert_eq!(url, "/v1/chat/completions");
    let sent: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(sent["model"], "gemma3:4b");
    assert_eq!(sent["temperature"], 0.5);
    assert_eq!(sent["stream"], true);
    assert_eq!(sent["messages"][0]["content"], "Say hello");
}

#[test]
fn an_error_status_carries_the_servers_message() {
    let (base, _requests) = serve(1);
    let endpoint = Endpoint::parse(&format!("{base}/elsewhere")).unwrap();
    let client = compass_ai::Client::new(endpoint, Reach::LocalOnly).unwrap();
    match client.models() {
        Err(AiError::Status { status, message }) => {
            assert_eq!(status, 404);
            assert_eq!(message, "no such model");
        }
        other => panic!("expected a status error, got {other:?}"),
    }
}

#[test]
fn a_cancelled_chat_says_so() {
    let (base, _requests) = serve(1);
    let client =
        compass_ai::Client::new(Endpoint::parse(&base).unwrap(), Reach::LocalOnly).unwrap();
    let request = ChatRequest::new("m", vec![ChatMessage::user("hi")]);
    let result = client.chat(&request, &AtomicBool::new(true), |_| {});
    assert!(matches!(result, Err(AiError::Cancelled)), "{result:?}");
}

/// The test the owner asked for: with AI on and a non-loopback endpoint, no
/// client is built and nothing is sent, until the remote opt-in is on.
#[test]
fn a_non_loopback_endpoint_is_refused_without_the_opt_in() {
    // TEST-NET-3: never routed, so a connection attempt would hang, not pass.
    let settings = Settings {
        enabled: true,
        endpoint: Some("http://203.0.113.9:11434".into()),
        ..Settings::default()
    };
    match settings.client() {
        Err(AiError::NotLocal(refused)) => {
            assert!(
                refused.to_string().contains("off this computer"),
                "{refused}"
            );
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert!(matches!(
        compass_ai::probe(&settings),
        compass_ai::Status::Unavailable(AiError::NotLocal(_))
    ));
}

#[cfg(unix)]
#[test]
fn a_unix_socket_endpoint_serves_the_same_api() {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::os::unix::net::UnixListener;

    let dir = std::env::temp_dir().join(format!("compass-ai-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("llama.sock");
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).unwrap();
    thread::spawn(move || {
        for stream in listener.incoming().take(2) {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let (kind, body) = if first.starts_with("GET /v1/models") {
                ("application/json", MODELS.to_owned())
            } else {
                ("text/event-stream", stream_body(&["over ", "a socket"]))
            };
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let settings = Settings {
        enabled: true,
        endpoint: Some(format!("unix:{}", path.display())),
        ..Settings::default()
    };
    let client = settings.client().unwrap();
    assert_eq!(client.models().unwrap().len(), 2);
    let answer = client
        .chat(
            &ChatRequest::new("qwen3:8b", vec![ChatMessage::user("hi")]),
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
    assert_eq!(answer, "over a socket");
    let _ = std::fs::remove_dir_all(&dir);
}
