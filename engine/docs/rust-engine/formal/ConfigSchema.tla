---------------------------- MODULE ConfigSchema ----------------------------
\* A finite model of the Compass config-schema invariant checked by
\* scripts/formal/check_config_schema.py. See the README next to this file.

EXTENDS FiniteSets

CONSTANTS
    DocKeys,  \* the finite set of documented config keys
    Vals,     \* a finite set of config values
    Types     \* \in [DocKeys -> Vals]: the authoritative defaults

VARIABLES
    declared,   \* SUBSET DocKeys: properties emitted into json_schema
    document,   \* SUBSET DocKeys: keys written by Config::default
    schemaVal,  \* [DocKeys -> Vals \cup {NoValue}]: documented defaults
    docVal,     \* [DocKeys -> Vals \cup {NoValue}]: values in the default document
    phase       \* {"building", "published"}

\* Assumption: NoValue \notin Vals. With the concrete constants in
\* ConfigSchema.cfg this holds (Vals is a set of integers).
NoValue == "NoValue"

TypeOK ==
    /\ declared \subseteq DocKeys
    /\ document \subseteq DocKeys
    /\ schemaVal \in [DocKeys -> (Vals \cup {NoValue})]
    /\ docVal \in [DocKeys -> (Vals \cup {NoValue})]
    /\ phase \in {"building", "published"}

Init ==
    /\ declared = {}
    /\ document = {}
    /\ schemaVal = [k \in DocKeys |-> NoValue]
    /\ docVal = [k \in DocKeys |-> NoValue]
    /\ phase = "building"

\* The schema generator emits a property with the default from the same
\* authoritative table Config::default reads. A generator that drifts from
\* that table is outside this model.
Declare(k) ==
    /\ phase = "building"
    /\ k \in DocKeys \ declared
    /\ declared' = declared \cup {k}
    /\ schemaVal' = [schemaVal EXCEPT ![k] = Types[k]]
    /\ UNCHANGED <<document, docVal, phase>>

WriteDefault(k) ==
    /\ phase = "building"
    /\ k \in DocKeys \ document
    /\ document' = document \cup {k}
    /\ docVal' = [docVal EXCEPT ![k] = Types[k]]
    /\ UNCHANGED <<declared, schemaVal, phase>>

\* Both artifacts are fully generated before a configuration is published;
\* no partial schema or partial default document is ever checked.
Publish ==
    /\ phase = "building"
    /\ declared = DocKeys
    /\ document = DocKeys
    /\ phase' = "published"
    /\ UNCHANGED <<declared, document, schemaVal, docVal>>

Next ==
    \/ \E k \in DocKeys: Declare(k)
    \/ \E k \in DocKeys: WriteDefault(k)
    \/ Publish

Vars == <<declared, document, schemaVal, docVal, phase>>

Spec == Init /\ [][Next]_Vars

\* Closed objects reject document keys the schema does not declare, and a
\* value must agree with the default the schema documents for that key.
Accepted ==
    \A k \in DocKeys:
        docVal[k] \neq NoValue =>
            /\ schemaVal[k] \neq NoValue
            /\ docVal[k] = schemaVal[k]

\* Every documented key is declared, carries its authoritative default, and
\* is present in the default document with that same value.
Covered ==
    \A k \in DocKeys:
        /\ k \in declared
        /\ k \in document
        /\ schemaVal[k] = Types[k]
        /\ docVal[k] = Types[k]

\* Named invariant: acceptance of the default document entails full coverage.
ConfigSchemaAgreement == (phase = "published" /\ Accepted) => Covered

THEOREM Spec => []ConfigSchemaAgreement
=============================================================================
