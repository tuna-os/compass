//! Deterministic simulation testing (DST) pilot for launch history.
//!
//! `JsonFrecencyStore` already takes its time from an injected [`Clock`], so the only other source
//! of nondeterminism in a test run is the order and content of the workload. This module supplies
//! that from a seed and drives a single-threaded event loop over launches, queries, restarts, and
//! a lost write at the save boundary. No wall-clock time, thread order, process identity, or global
//! random state reaches the component: a seed is a complete description of a run.

use std::sync::Arc;

use compass_core::frecency::{FrecencyRecord, JsonFrecencyStore};
use compass_core::{Clock, FrecencyStore, ManualClock};
use proptest::prelude::*;

/// 2024-01-01T00:00:00Z. A fixed epoch keeps traces free of wall-clock time.
const T0: i64 = 1_704_067_200;
const KEYS: [&str; 4] = [
    "firefox.desktop",
    "gimp.desktop",
    "nautilus.desktop",
    "terminal.desktop",
];
const STEPS_PER_ACTION: usize = 6;
const MAX_STEP_SECONDS: u64 = 3_600;

/// SplitMix64: a small, seeded generator that advances identically on every replay. The component
/// under test has no randomness of its own, so this is the only randomness in the simulation.
#[derive(Debug, Clone)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next_u64() % bound
    }
}

#[derive(Debug, Clone, Copy)]
enum Action {
    Launch,
    Query,
    Restart,
    LostWrite,
}

const ACTIONS: [Action; 4] = [
    Action::Launch,
    Action::Query,
    Action::Restart,
    Action::LostWrite,
];

/// Fisher-Yates over a fixed multiset. Every seed runs the same number of each action, but in a
/// seed-controlled order, so coverage stays constant while scheduling varies.
fn schedule(rng: &mut Rng) -> Vec<Action> {
    let mut events = Vec::with_capacity(ACTIONS.len() * STEPS_PER_ACTION);
    for action in ACTIONS {
        for _ in 0..STEPS_PER_ACTION {
            events.push(action);
        }
    }
    for i in (1..events.len()).rev() {
        let j = rng.below(i as u64 + 1) as usize;
        events.swap(i, j);
    }
    events
}

fn summarize(store: &JsonFrecencyStore) -> String {
    store
        .records()
        .into_iter()
        .map(|(key, record)| {
            format!(
                "{key}={}/{}",
                record.launch_count,
                record.last_launched_at.unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

type Replay = (Vec<String>, Vec<(String, FrecencyRecord)>);

/// Drive one run from `seed` alone and return its observable trace and final records.
fn run(seed: u64) -> Replay {
    let dir = tempfile::tempdir().expect("a scratch data dir");
    let path = dir.path().join("frecency.json");
    let clock = Arc::new(ManualClock::new(T0));
    let mut rng = Rng::new(seed);
    let events = schedule(&mut rng);

    let mut store = JsonFrecencyStore::open_with_clock(&path, clock.clone()).expect("open store");
    let mut trace = Vec::with_capacity(events.len());

    for (step, action) in events.into_iter().enumerate() {
        clock.advance(rng.below(MAX_STEP_SECONDS + 1) as i64);
        let now = clock.now_unix();
        let key = KEYS[rng.below(KEYS.len() as u64) as usize];

        let line = match action {
            Action::Launch => {
                store.record_launch(key).expect("record launch");
                let record = store.record(key).expect("the launch was just recorded");
                format!(
                    "launch {key} at {now}: count={} last={:?}",
                    record.launch_count, record.last_launched_at
                )
            }
            Action::Query => {
                let score = store
                    .record(key)
                    .map(|record| record.score_at(store.now()))
                    .unwrap_or(0.0);
                format!("query {key} at {now}: score={:016x}", score.to_bits())
            }
            Action::Restart => {
                drop(store);
                store = JsonFrecencyStore::open_with_clock(&path, clock.clone())
                    .expect("restart from the committed store");
                format!("restart at {now}: {}", summarize(&store))
            }
            Action::LostWrite => {
                // The write boundary is `record_launch` -> `persist` -> `atomic_write`. Keep the
                // last committed bytes, let the process record a launch, then simulate the write
                // never reaching disk and restart from what actually committed.
                let committed = match std::fs::read(&path) {
                    Ok(bytes) => bytes,
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                    Err(err) => panic!("read committed store: {err}"),
                };
                let before = store.record(key);
                store
                    .record_launch(key)
                    .expect("launch before losing the write");
                std::fs::write(&path, &committed).expect("restore committed bytes");
                drop(store);
                store = JsonFrecencyStore::open_with_clock(&path, clock.clone())
                    .expect("restart after the lost write");
                let after = store.record(key);
                assert_eq!(
                    after, before,
                    "a lost write must leave the committed record unchanged"
                );
                format!(
                    "lost-write {key} at {now}: count={} last={:?}",
                    after.map_or(0, |record| record.launch_count),
                    after.and_then(|record| record.last_launched_at)
                )
            }
        };
        trace.push(format!("{step:02} {line}"));
    }

    (trace, store.records())
}

proptest! {
    /// The seed is printed by proptest on failure and is also part of the failure message, so a
    /// diverging run can be replayed with the named-seed test below.
    #[test]
    fn replaying_a_seed_reproduces_the_whole_run(seed in any::<u64>()) {
        let first = run(seed);
        let second = run(seed);

        prop_assert_eq!(&first, &second, "seed {}: replay diverged", seed);
        prop_assert_eq!(first.0.len(), ACTIONS.len() * STEPS_PER_ACTION);
        prop_assert!(first.0.iter().any(|line| line.contains(" launch ")), "seed {seed}: no launch");
        prop_assert!(first.0.iter().any(|line| line.contains(" query ")), "seed {seed}: no query");
        prop_assert!(first.0.iter().any(|line| line.contains(" restart ")), "seed {seed}: no restart");
        prop_assert!(first.0.iter().any(|line| line.contains(" lost-write ")), "seed {seed}: no lost write");
    }
}

/// A stable seed a person can paste into a debugger without reading proptest output.
#[test]
fn the_named_seed_is_replayable_from_its_number_alone() {
    const SEED: u64 = 0xD15_7EED;

    assert_eq!(run(SEED), run(SEED), "seed {SEED}: replay diverged");
}
