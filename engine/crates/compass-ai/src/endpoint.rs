//! Where the model server is: an HTTP base URL or a unix socket.
//!
//! The setting is one line of text, so the forms are the ones people already
//! copy from their model server's documentation:
//!
//! * `http://127.0.0.1:8080` (llama.cpp), `http://localhost:11434` (Ollama),
//!   `http://localhost:1234` (LM Studio): the OpenAI API under `/v1`.
//! * `http://localhost:8000/api/v1` (Lemonade): a URL with a path is taken as
//!   the API base as it is, so a server that mounts the API elsewhere works.
//! * `unix:/run/user/1000/llama.sock` or `unix:///run/…`: a unix socket,
//!   with the API under `/v1`.
//!
//! Parsing says nothing about locality; [`crate::locality`] decides that.

use std::path::PathBuf;

/// A parsed endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// An HTTP(S) server; `base` is the API base, with no trailing slash
    /// (`http://127.0.0.1:8080/v1`).
    Http {
        /// The API base URL.
        base: url::Url,
    },
    /// A server on a unix socket, with the API under `/v1`.
    Unix {
        /// The socket's absolute path.
        path: PathBuf,
    },
}

/// Why an endpoint setting cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EndpointError {
    /// The text is not a URL or a `unix:` path.
    #[error(
        "{0:?} is not an AI endpoint. Use a URL such as http://127.0.0.1:8080, or unix:/path/to/socket."
    )]
    Unparseable(String),
    /// A scheme other than `http`, `https` or `unix`.
    #[error("AI endpoints use http, https or unix, not {0}.")]
    Scheme(String),
    /// A `unix:` endpoint whose path is not absolute.
    #[error(
        "A unix socket endpoint needs an absolute path, such as unix:/run/user/1000/llama.sock."
    )]
    RelativeSocket,
    /// User names, passwords, queries or fragments, which an API base has no
    /// use for and which would otherwise be sent somewhere surprising.
    #[error("An AI endpoint is a plain address; leave out user names, passwords, ? and #.")]
    Extras,
}

impl Endpoint {
    /// Reads the `ai.endpoint` setting.
    ///
    /// # Errors
    ///
    /// [`EndpointError`] when the text is not one of the forms in the module
    /// docs.
    pub fn parse(text: &str) -> Result<Self, EndpointError> {
        let text = text.trim();
        if let Some(rest) = text.strip_prefix("unix:") {
            let path = rest.strip_prefix("//").unwrap_or(rest);
            if !path.starts_with('/') {
                return Err(EndpointError::RelativeSocket);
            }
            return Ok(Self::Unix {
                path: PathBuf::from(path),
            });
        }
        let mut url =
            url::Url::parse(text).map_err(|_| EndpointError::Unparseable(text.to_owned()))?;
        match url.scheme() {
            "http" | "https" => {}
            other => return Err(EndpointError::Scheme(other.to_owned())),
        }
        if url.host().is_none() {
            return Err(EndpointError::Unparseable(text.to_owned()));
        }
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(EndpointError::Extras);
        }
        let path = url.path().trim_end_matches('/').to_owned();
        url.set_path(if path.is_empty() { "/v1" } else { &path });
        Ok(Self::Http { base: url })
    }

    /// The URL of `path` under the API base (`models`, `chat/completions`).
    ///
    /// A unix-socket endpoint gets `http://localhost/v1/<path>`: the host is
    /// only the `Host` header, since the connector ignores it.
    #[must_use]
    pub fn url(&self, path: &str) -> String {
        match self {
            Self::Http { base } => format!("{}/{path}", base.as_str().trim_end_matches('/')),
            Self::Unix { .. } => format!("http://localhost/v1/{path}"),
        }
    }

    /// How the endpoint is shown: the URL, or `unix:<path>`.
    #[must_use]
    pub fn display(&self) -> String {
        match self {
            Self::Http { base } => base.to_string(),
            Self::Unix { path } => format!("unix:{}", path.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_server_address_gets_the_openai_base() {
        let endpoint = Endpoint::parse("http://localhost:11434").unwrap();
        assert_eq!(endpoint.url("models"), "http://localhost:11434/v1/models");
        let endpoint = Endpoint::parse("http://127.0.0.1:8080/").unwrap();
        assert_eq!(
            endpoint.url("chat/completions"),
            "http://127.0.0.1:8080/v1/chat/completions"
        );
    }

    #[test]
    fn a_url_with_a_path_is_the_base_as_written() {
        let endpoint = Endpoint::parse("http://localhost:8000/api/v1/").unwrap();
        assert_eq!(
            endpoint.url("models"),
            "http://localhost:8000/api/v1/models"
        );
    }

    #[test]
    fn unix_sockets_take_either_spelling_and_must_be_absolute() {
        let one = Endpoint::parse("unix:/run/user/1000/llama.sock").unwrap();
        let two = Endpoint::parse("unix:///run/user/1000/llama.sock").unwrap();
        assert_eq!(one, two);
        assert_eq!(one.url("models"), "http://localhost/v1/models");
        assert_eq!(
            Endpoint::parse("unix:llama.sock"),
            Err(EndpointError::RelativeSocket)
        );
    }

    #[test]
    fn other_schemes_and_credentials_are_refused() {
        assert!(matches!(
            Endpoint::parse("ftp://localhost"),
            Err(EndpointError::Scheme(_))
        ));
        assert_eq!(
            Endpoint::parse("http://me:secret@localhost:8080"),
            Err(EndpointError::Extras)
        );
        assert!(Endpoint::parse("localhost:8080").is_err());
        assert!(Endpoint::parse("").is_err());
    }
}
