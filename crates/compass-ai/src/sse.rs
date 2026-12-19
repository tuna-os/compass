//! A streamed chat completion: server-sent events in, text deltas out.
//!
//! The event framing is `eventsource-stream`'s (the parser `async-openai` and
//! `reqwest-eventsource` use), so field parsing, `\r\n` line ends, comments
//! and UTF-8 split across reads are its business. It is a `Stream`; the
//! client is blocking, so the bytes come from an iterator over the response
//! body and the stream is driven with [`futures_executor::block_on_stream`]
//! on the calling thread, which is the blocking worker the request runs on.
//!
//! The property tests in `tests/properties.rs` hold this to: however the body
//! is split into reads, the deltas are the same; and no bytes make it panic.

use std::io;

use eventsource_stream::Eventsource as _;
use futures_util::stream;

use crate::AiError;
use crate::openai::{Chunk, parse_chunk};

/// The text deltas of a streamed chat completion, read from `reads`, until
/// `[DONE]` or the end of the body. Each item is one non-empty delta.
pub fn deltas<I>(reads: I) -> impl Iterator<Item = Result<String, AiError>>
where
    I: Iterator<Item = io::Result<Vec<u8>>> + Unpin,
{
    let events = futures_executor::block_on_stream(stream::iter(reads).eventsource());
    let mut done = false;
    events
        .map_while(move |event| {
            if done {
                return None;
            }
            let item = match event {
                Ok(event) => match parse_chunk(&event.data) {
                    Ok(Chunk::Done) => {
                        done = true;
                        return None;
                    }
                    Ok(Chunk::Delta(text)) => Ok(text),
                    Err(err) => {
                        done = true;
                        Err(err)
                    }
                },
                Err(eventsource_stream::EventStreamError::Transport(err)) => {
                    done = true;
                    Err(AiError::Transport(err.to_string()))
                }
                Err(err) => {
                    done = true;
                    Err(AiError::Protocol(err.to_string()))
                }
            };
            Some(item)
        })
        .filter(|item| !matches!(item, Ok(text) if text.is_empty()))
}

/// Every delta of a whole body, joined; what a test or a non-streaming caller
/// wants.
///
/// # Errors
///
/// The first [`AiError`] the stream carried.
pub fn collect(body: &[u8]) -> Result<String, AiError> {
    deltas(std::iter::once(Ok(body.to_vec()))).collect()
}
