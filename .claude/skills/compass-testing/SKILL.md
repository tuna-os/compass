---
name: compass-testing
description: "Use when changing parsers, normalisers, ranking, stateful logic with clocks or retries, protocols or state machines, or a small high-leverage invariant in Compass: choose a testing technique and ship a named test with a stated property."
---

# Compass testing

A logic change is not done until the change itself contains a **named test** whose name states a **property** the implementation must hold. "Add tests" is not a plan, and a test that replays one happy-path input is not a property. If you cannot state the property in one sentence, you do not understand the change yet.

Pick the technique by what the code does:

- **Properties** — parsers, normalisers, ranking. Generate inputs and assert an invariant that holds for all of them: round-trip, idempotence, monotonicity, order-independence, no panic on malformed bytes. `proptest` is already a dev-dependency of `compass-core`, `compass-ipc` and `compass-search`; use it where present, otherwise write generated cases without adding a dependency. Named files: `tests/properties.rs`, `tests/proptests.rs`.
- **Deterministic simulation (DST)** — stateful logic with clocks, retries, timers or background warming. Own time and randomness at the seam, drive the state through a scripted sequence of events, and assert the end state and the invariant after each step. Vary the seed or the event order instead of sleeping. Named file: `tests/deterministic_sim.rs`.
- **Model-based tests (MBT)** — protocols and state machines (IPC framing, platform handshakes, install and upgrade flows). Write a small model of the legal transitions, generate sequences of messages or events, and check the implementation against the model, including illegal transitions. Named file: `tests/model_based.rs`.
- **Proofs** — only for a small, high-leverage invariant a test cannot cover, such as a safety property of a concurrency protocol. Name the invariant, keep the model beside the code, and update it when the code changes. Do not add a prover or dependency for a single assertion; a test with a stated property is the default.

Before finishing, check that the named test fails when its property is broken, not just when the code stops compiling, and run the smallest rung of the test ladder in `AGENTS.md` that exercises it.

CI enforces the floor in `scripts/ci/check-testing-coverage.py`: every crate declaring a parser dependency (`serde_json`, `toml`, `nom`, and similar) must have at least one of those four named files. Crates already on main are listed as legacy exceptions in that script; never add a crate to that list for new work — add a named test with a stated property instead.
