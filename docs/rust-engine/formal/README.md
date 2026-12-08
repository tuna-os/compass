# Formal verification pilot: config-schema agreement

This pilot follows Jon Seager's [*Better testing for better software*](https://jnsgr.uk/2026/12/better-testing-for-better-software/) (also on [Ubuntu Discourse](https://discourse.ubuntu.com/t/better-testing-for-better-software/92889)): a proof states a property that holds for every case the assumptions admit, rather than sampling cases with tests. Safe sequential Rust maps naturally onto a finite state model, so the first target is the config-schema invariant already checked concretely by `crates/compass-core/tests/config_schema.rs`.

## The invariant

For a published configuration, if the default document produced by `Config::default` is accepted by the generated `json_schema`, then every documented key is declared in that schema with its authoritative default, and the default document carries that same value. In TLA+ this is the named invariant `ConfigSchemaAgreement`:

```tla
ConfigSchemaAgreement == (phase = "published" /\ Accepted) => Covered
```

`ConfigSchema.tla` states the state variables, the `Init` predicate and the `Next` relation (`Declare`, `WriteDefault`, `Publish`) explicitly. `ConfigSchema.cfg` instantiates one small finite case.

## Assumptions

The model is an abstraction of the Rust types, not a translation of the Rust code. It holds under these assumptions:

1. `DocKeys` is finite and complete: it is the set of documented config keys. The concrete instance uses four representative leaf names from the real table (`hotkey`, `max_results`, `theme`, `auto_update`); the Python checker ranges over all 16 functions `Types: DocKeys -> Vals` for `Vals = {0, 1}`.
2. The schema generator and `Config::default` both take each key's value from the same authoritative table `Types`, so a generator that drifts from that table is outside the model.
3. A configuration is published only after every documented key has been declared and written into the default document; no partial artifact is published.
4. Closed schema objects reject document keys the schema does not declare; a documented default is an annotation that the document value must agree with. Runtime JSON Schema validation of types and enums is not modelled.
5. `NoValue` (the "not yet generated" marker) is not a member of `Vals`.

The existing Rust test remains the check against the real, 19-key table. This pilot does not replace it and proves nothing about the Rust implementation itself.

## Running the checker

No mechanical proof tool is installed here: `tlacmd`, `tlc`, `java` and `lean` are all absent. Nothing was installed. The exhaustive Python checker was run instead; it uses only the standard library and enumerates the same finite state space as the TLA+ model.

```sh
python3 scripts/formal/check_config_schema.py
```

Observed result:

```
checked 16 Types maps, 4112 reachable states
ok   ConfigSchemaAgreement holds in every reachable state
ok   negative control: early publish produces 1280 violation(s)
```

The checker also runs a negative control: dropping assumption 3 (allowing `Publish` before both artifacts are complete) makes the same invariant fail. That is what keeps the positive result from being a rubber stamp.

Where TLC is installed, the TLA+ model can be checked separately from `docs/rust-engine/formal`:

```sh
tlacmd -config ConfigSchema.cfg ConfigSchema.tla
```

That command was recorded but could not be run in this environment.

## Files

- `ConfigSchema.tla` — state variables, next-state relation and named invariant.
- `ConfigSchema.cfg` — concrete finite constants for TLC.
- `../../scripts/formal/check_config_schema.py` — exhaustive checker for the same model.
