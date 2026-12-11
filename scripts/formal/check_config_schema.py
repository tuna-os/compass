#!/usr/bin/env python3
"""Exhaustively check the finite ConfigSchema model beside docs/rust-engine/formal.

The state space mirrors docs/rust-engine/formal/ConfigSchema.tla exactly:
declared, document, schemaVal, docVal and phase. For every function
Types: DocKeys -> Vals over the finite instance below it explores every
reachable state and checks ConfigSchemaAgreement. A negative control then
drops the Publish guard and requires the checker to report a violation, so a
checker that silently accepts everything cannot pass.

Usage: python3 scripts/formal/check_config_schema.py
"""

import itertools
import sys

KEYS = ("hotkey", "max_results", "theme", "auto_update")
VALS = (0, 1)
NO_VALUE = "NoValue"
BUILDING, PUBLISHED = "building", "published"
ALL_KEYS = frozenset(range(len(KEYS)))


def successors(state, types, allow_early_publish):
    declared, document, schema_val, doc_val, phase = state
    if phase != BUILDING:
        return
    for k in range(len(KEYS)):
        if k not in declared:
            next_schema = list(schema_val)
            next_schema[k] = types[k]
            yield (declared | {k}, document, tuple(next_schema), doc_val, BUILDING)
        if k not in document:
            next_doc = list(doc_val)
            next_doc[k] = types[k]
            yield (declared, document | {k}, schema_val, tuple(next_doc), BUILDING)
    if allow_early_publish or (declared == ALL_KEYS and document == ALL_KEYS):
        yield (declared, document, schema_val, doc_val, PUBLISHED)


def violated(state, types):
    declared, document, schema_val, doc_val, phase = state
    if phase != PUBLISHED:
        return False
    accepted = all(
        doc_val[k] == NO_VALUE
        or (schema_val[k] != NO_VALUE and doc_val[k] == schema_val[k])
        for k in range(len(KEYS))
    )
    if not accepted:
        return False
    return any(
        k not in declared
        or k not in document
        or schema_val[k] != types[k]
        or doc_val[k] != types[k]
        for k in range(len(KEYS))
    )


def check(types, allow_early_publish=False):
    init = (
        frozenset(),
        frozenset(),
        (NO_VALUE,) * len(KEYS),
        (NO_VALUE,) * len(KEYS),
        BUILDING,
    )
    seen = {init}
    pending = [init]
    failures = []
    while pending:
        state = pending.pop()
        if violated(state, types):
            failures.append(state)
        for nxt in successors(state, types, allow_early_publish):
            if nxt not in seen:
                seen.add(nxt)
                pending.append(nxt)
    return len(seen), failures


def main():
    types_maps = list(itertools.product(VALS, repeat=len(KEYS)))
    states = 0
    failures = []
    for types in types_maps:
        count, bad = check(types)
        states += count
        failures.extend((types, state) for state in bad)
    print(f"checked {len(types_maps)} Types maps, {states} reachable states")
    if failures:
        types, state = failures[0]
        print(f"FAIL: ConfigSchemaAgreement violated for Types={types} at {state}")
        return 1
    print("ok   ConfigSchemaAgreement holds in every reachable state")

    control = 0
    for types in types_maps:
        _, bad = check(types, allow_early_publish=True)
        control += len(bad)
    if control == 0:
        print("FAIL: negative control did not detect an early publish")
        return 1
    print(f"ok   negative control: early publish produces {control} violation(s)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
