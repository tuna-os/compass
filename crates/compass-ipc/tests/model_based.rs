//! Model-based pilot for the IPC framing state machine.
//!
//! The model is deliberately small and lives only in this test. An abstract
//! connection is in one of five states: `Unconnected` before any frame,
//! `Framing(id)` after a prefix and a partial body, `Connected` after a full
//! valid frame, `Failed` after a codec error, and `Closed` after EOF.
//!
//! Modelled transitions: `Handshake` (an `AttachWindow` envelope at the current
//! protocol version) and `ValidFrame` (a `Ping` envelope) deliver a frame;
//! `PartialFrame` leaves the connection framing and `CompleteFrame` finishes
//! that frame; `MalformedFrame` (truncated postcard) and `OversizedPrefix`
//! fail the decoder; `Eof` closes it; `Reset` reconnects. A data event arriving
//! on a failed, closed or half-open connection reconnects first; EOF mid-frame
//! is observed on the half-open connection itself.
//!
//! Every step feeds the real `FrameCodec` and compares its decode result and
//! the resulting abstract state with the model's prediction. proptest shrinks
//! disagreeing sequences and prints the whole sequence in the failure.
//!
//! Out of scope: real Unix sockets, `Client`/`Listener`/`WindowClient`, their
//! version and correlation-id checks, remote errors, timeouts and concurrency.
//! EOF is only the byte-stream observation "no more input, no frame"; the
//! transport's `ConnectionClosed` and `decode_eof` buffering are not modelled.
//! Frames are built with the same `FrameCodec`/`BytesMut` pattern as
//! `framing.rs` and `proptests.rs`; no new fixtures or dependencies.

use std::fmt::Write as FmtWrite;

use compass_ipc::codec::{FrameCodec, LENGTH_PREFIX_LEN};
use compass_ipc::{Error, PROTOCOL_VERSION, Request, RequestEnvelope};
use proptest::prelude::*;
use proptest::test_runner::TestCaseError;
use tokio_util::bytes::{BufMut, BytesMut};
use tokio_util::codec::{Decoder, Encoder};

/// Same order of magnitude as the PBT tests: hostile prefixes stay small.
const MAX_FRAME_LEN: usize = 64 * 1024;
const OVERSIZED_LEN: usize = MAX_FRAME_LEN + 1;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Command {
    Handshake,
    ValidFrame(u64),
    MalformedFrame,
    OversizedPrefix,
    PartialFrame(u64),
    CompleteFrame,
    Eof,
    Reset,
}

fn command() -> impl Strategy<Value = Command> {
    prop_oneof![
        1 => Just(Command::Handshake),
        3 => any::<u64>().prop_map(Command::ValidFrame),
        1 => Just(Command::MalformedFrame),
        1 => Just(Command::OversizedPrefix),
        3 => any::<u64>().prop_map(Command::PartialFrame),
        3 => Just(Command::CompleteFrame),
        1 => Just(Command::Eof),
        1 => Just(Command::Reset),
    ]
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Unconnected,
    Framing(u64),
    Connected,
    Failed,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Payload {
    Handshake,
    Ping,
}

/// What the harness feeds the real codec for one modelled command.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    Reset,
    FeedFull { id: u64, payload: Payload },
    FeedMalformed,
    FeedOversized,
    FeedPartial { id: u64 },
    FeedRest { id: u64 },
    NoBytes,
    Eof,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Expected {
    NoFrame,
    Message { id: u64, payload: Payload },
    DecodeError,
    FrameTooLarge { len: usize, max: usize },
}

#[derive(Debug, PartialEq, Eq)]
enum Observed {
    NoFrame,
    Message(RequestEnvelope),
    DecodeError,
    FrameTooLarge { len: usize, max: usize },
}

/// The abstract transition function: one command, its concrete action(s), the
/// predicted state and the predicted decoder response.
fn plan(state: &State, command: &Command) -> (Vec<Action>, State, Expected) {
    if matches!(command, Command::Reset) {
        return (vec![Action::Reset], State::Unconnected, Expected::NoFrame);
    }
    if let (State::Framing(id), Command::CompleteFrame) = (state, command) {
        return (
            vec![Action::FeedRest { id: *id }],
            State::Connected,
            Expected::Message {
                id: *id,
                payload: Payload::Ping,
            },
        );
    }
    if let (State::Framing(_), Command::Eof) = (state, command) {
        return (vec![Action::Eof], State::Closed, Expected::NoFrame);
    }

    let mut actions = Vec::new();
    let base = if matches!(state, State::Unconnected | State::Connected) {
        state.clone()
    } else {
        actions.push(Action::Reset);
        State::Unconnected
    };

    let (action, next, expected) = match command {
        Command::Handshake => (
            Action::FeedFull {
                id: 1,
                payload: Payload::Handshake,
            },
            State::Connected,
            Expected::Message {
                id: 1,
                payload: Payload::Handshake,
            },
        ),
        Command::ValidFrame(id) => (
            Action::FeedFull {
                id: *id,
                payload: Payload::Ping,
            },
            State::Connected,
            Expected::Message {
                id: *id,
                payload: Payload::Ping,
            },
        ),
        Command::MalformedFrame => (Action::FeedMalformed, State::Failed, Expected::DecodeError),
        Command::OversizedPrefix => (
            Action::FeedOversized,
            State::Failed,
            Expected::FrameTooLarge {
                len: OVERSIZED_LEN,
                max: MAX_FRAME_LEN,
            },
        ),
        Command::PartialFrame(id) => (
            Action::FeedPartial { id: *id },
            State::Framing(*id),
            Expected::NoFrame,
        ),
        Command::CompleteFrame => (Action::NoBytes, base, Expected::NoFrame),
        Command::Eof => (Action::Eof, State::Closed, Expected::NoFrame),
        Command::Reset => unreachable!("handled above"),
    };
    actions.push(action);
    (actions, next, expected)
}

struct Codec {
    decoder: FrameCodec<RequestEnvelope>,
    buf: BytesMut,
}

impl Codec {
    fn new() -> Self {
        Self {
            decoder: FrameCodec::with_max_frame_len(MAX_FRAME_LEN),
            buf: BytesMut::new(),
        }
    }
}

fn frame(id: u64, payload: Payload) -> BytesMut {
    let request = match payload {
        Payload::Handshake => Request::AttachWindow,
        Payload::Ping => Request::Ping,
    };
    let envelope = RequestEnvelope::new(id, request);
    let mut out = BytesMut::new();
    FrameCodec::<RequestEnvelope>::new()
        .encode(&envelope, &mut out)
        .expect("encoding a test frame cannot fail");
    out
}

/// A prefix plus part of the body: enough to consume the prefix, not enough
/// for `postcard` to deserialize the envelope.
fn partial_split(full: &BytesMut) -> usize {
    LENGTH_PREFIX_LEN + (full.len() - LENGTH_PREFIX_LEN) / 2
}

fn read(codec: &mut Codec) -> Observed {
    match codec.decoder.decode(&mut codec.buf) {
        Ok(Some(envelope)) => Observed::Message(envelope),
        Ok(None) => Observed::NoFrame,
        Err(Error::Decode(_)) => Observed::DecodeError,
        Err(Error::FrameTooLarge { len, max }) => Observed::FrameTooLarge { len, max },
        Err(other) => panic!("unexpected codec error: {other}"),
    }
}

fn apply(codec: &mut Codec, action: &Action) -> Observed {
    match action {
        Action::Reset => {
            *codec = Codec::new();
            Observed::NoFrame
        }
        Action::FeedFull { id, payload } => {
            codec.buf.extend_from_slice(&frame(*id, *payload));
            read(codec)
        }
        Action::FeedMalformed => {
            // One byte of a valid envelope is a truncated postcard value.
            let valid = frame(1, Payload::Handshake);
            codec.buf.put_u32_le(1);
            codec.buf.put_u8(valid[LENGTH_PREFIX_LEN]);
            read(codec)
        }
        Action::FeedOversized => {
            codec.buf.put_u32_le(OVERSIZED_LEN as u32);
            read(codec)
        }
        Action::FeedPartial { id } => {
            let full = frame(*id, Payload::Ping);
            let cut = partial_split(&full);
            codec.buf.extend_from_slice(&full[..cut]);
            read(codec)
        }
        Action::FeedRest { id } => {
            let full = frame(*id, Payload::Ping);
            let cut = partial_split(&full);
            codec.buf.extend_from_slice(&full[cut..]);
            read(codec)
        }
        Action::NoBytes => read(codec),
        Action::Eof => {
            codec.buf.clear();
            read(codec)
        }
    }
}

/// The state read off the codec's own response and the event that produced it.
fn observed_state(state: &State, action: &Action, observed: &Observed) -> State {
    match observed {
        Observed::DecodeError | Observed::FrameTooLarge { .. } => State::Failed,
        Observed::Message(_) => State::Connected,
        Observed::NoFrame => match action {
            Action::FeedPartial { id } => State::Framing(*id),
            Action::Eof => State::Closed,
            Action::NoBytes if *state == State::Connected => State::Connected,
            _ => State::Unconnected,
        },
    }
}

fn agrees(expected: &Expected, observed: &Observed) -> bool {
    match (expected, observed) {
        (Expected::NoFrame, Observed::NoFrame) => true,
        (Expected::DecodeError, Observed::DecodeError) => true,
        (
            Expected::FrameTooLarge { len, max },
            Observed::FrameTooLarge {
                len: got_len,
                max: got_max,
            },
        ) => len == got_len && max == got_max,
        (Expected::Message { id, payload }, Observed::Message(envelope)) => {
            let request = match payload {
                Payload::Handshake => Request::AttachWindow,
                Payload::Ping => Request::Ping,
            };
            envelope.id == *id
                && envelope.version == PROTOCOL_VERSION
                && envelope.request == request
        }
        _ => false,
    }
}

fn run(commands: &[Command]) -> Result<(), TestCaseError> {
    let mut codec = Codec::new();
    let mut state = State::Unconnected;
    let mut trace = String::new();

    for (index, command) in commands.iter().enumerate() {
        let (actions, next, expected) = plan(&state, command);
        let mut observed = Observed::NoFrame;
        for action in &actions {
            observed = apply(&mut codec, action);
        }
        let last = actions.last().expect("every plan has an action");
        let seen = observed_state(&state, last, &observed);

        if seen != next || !agrees(&expected, &observed) {
            return Err(TestCaseError::fail(format!(
                "step {index}: command {command:?}, actions {actions:?}\n  model: {expected:?} => {next:?}\n  codec: {observed:?} => {seen:?}\nsequence: {commands:?}\ntrace:\n{trace}"
            )));
        }

        writeln!(trace, "{index}: {command:?} -> {seen:?}")
            .expect("writing to a String cannot fail");
        state = next;
    }

    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// The model is the oracle for every command in a generated sequence.
    #[test]
    fn codec_states_follow_the_model(
        commands in proptest::collection::vec(command(), 0..16),
    ) {
        run(&commands)?;
    }
}
