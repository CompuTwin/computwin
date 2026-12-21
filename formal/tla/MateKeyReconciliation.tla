------------------------ MODULE MateKeyReconciliation ------------------------
\* Formal specification of the mate-key reconciliation contract.
\*
\* This intentionally does not model Starlark or any specific mate-key
\* algorithm.  TLC explores bounded assignments from source and target ports to
\* abstract keys, then verifies the contract we care about:
\*
\*   - no-match sentinel keys do not produce cables
\*   - every real key is either exactly one source + exactly one target, or the
\*     reconciliation rejects the assignment
\*   - accepted assignments produce one physical cable per real paired key
\*   - cable and strand counts are derived from those paired keys
\*
\* Corresponds to: crates/fabric-expand/src/reconcile_mate_keys.rs
\*                 crates/fabric-verify/src/invariants.rs

EXTENDS Integers, FiniteSets

CONSTANTS
    NumSources,          \* number of source-side connector entries
    NumTargets,          \* number of target-side connector entries
    KeyValues,           \* finite key universe, including no-match keys
    NoMatchKeys,         \* sentinel keys intentionally ignored by reconciliation
    ConnectorCapacity    \* strands per accepted cable in this bounded model

VARIABLES
    sourceKey,           \* function: source port -> key
    targetKey,           \* function: target port -> key
    connections,         \* set of <<source, target, key>>
    rejected,            \* TRUE iff any real key violates the pairing contract
    cableCount,          \* number of accepted physical cables
    totalStrands,        \* sum of strands across accepted physical cables
    done

vars == <<sourceKey, targetKey, connections, rejected,
          cableCount, totalStrands, done>>

SourcePorts == 1..NumSources
TargetPorts == 1..NumTargets

SourceEntries(sk, key) == {s \in SourcePorts : sk[s] = key}
TargetEntries(tk, key) == {t \in TargetPorts : tk[t] = key}

UsedKeys(sk, tk) ==
    {sk[s] : s \in SourcePorts} \cup {tk[t] : t \in TargetPorts}

RealKeys(sk, tk) == UsedKeys(sk, tk) \ NoMatchKeys

BadKeys(sk, tk) ==
    {key \in RealKeys(sk, tk) :
        \/ Cardinality(SourceEntries(sk, key)) # 1
        \/ Cardinality(TargetEntries(tk, key)) # 1}

PairedConnections(sk, tk) ==
    {c \in SourcePorts \X TargetPorts \X RealKeys(sk, tk) :
        /\ sk[c[1]] = c[3]
        /\ tk[c[2]] = c[3]}

Init ==
    \E sk \in [SourcePorts -> KeyValues],
       tk \in [TargetPorts -> KeyValues] :
        LET bad == BadKeys(sk, tk)
            accepted == bad = {}
            paired == PairedConnections(sk, tk)
        IN
            /\ sourceKey = sk
            /\ targetKey = tk
            /\ rejected = ~accepted
            /\ connections = IF accepted THEN paired ELSE {}
            /\ cableCount = IF accepted THEN Cardinality(paired) ELSE 0
            /\ totalStrands = cableCount * ConnectorCapacity
            /\ done = TRUE

Next == UNCHANGED vars

Spec == Init /\ [][Next]_vars

\* ==========================================================================
\* Invariants
\* ==========================================================================

TypeOK ==
    /\ sourceKey \in [SourcePorts -> KeyValues]
    /\ targetKey \in [TargetPorts -> KeyValues]
    /\ connections \subseteq SourcePorts \X TargetPorts \X KeyValues
    /\ rejected \in BOOLEAN
    /\ cableCount \in 0..(NumSources * NumTargets)
    /\ totalStrands \in 0..(NumSources * NumTargets * ConnectorCapacity)
    /\ done \in BOOLEAN

\* Every accepted real key has exactly one source and one target.
AcceptedKeysPaired ==
    done /\ ~rejected =>
        \A key \in RealKeys(sourceKey, targetKey) :
            /\ Cardinality(SourceEntries(sourceKey, key)) = 1
            /\ Cardinality(TargetEntries(targetKey, key)) = 1

\* Rejection is exactly the existence of a stranded or colliding real key.
RejectedIffContractViolation ==
    done => (rejected <=> BadKeys(sourceKey, targetKey) # {})

\* No accepted cable is produced for a no-match sentinel.
NoSentinelCables ==
    done => \A c \in connections : c[3] \notin NoMatchKeys

\* Accepted cables preserve the real key set exactly.
ConnectionKeysExactlyRealKeys ==
    done /\ ~rejected =>
        {c[3] : c \in connections} = RealKeys(sourceKey, targetKey)

\* No source or target connector entry is consumed by more than one cable.
NoPortReuse ==
    done /\ ~rejected =>
        \A c1, c2 \in connections :
            c1 # c2 => /\ c1[1] # c2[1]
                        /\ c1[2] # c2[2]

\* One physical cable per accepted real paired key.
ConnectionCountMatchesPairedKeys ==
    done /\ ~rejected =>
        Cardinality(connections) = Cardinality(RealKeys(sourceKey, targetKey))

\* Cable count is not independently chosen; it follows from accepted pairs.
CableCountMatchesConnectionCount ==
    done => cableCount = Cardinality(connections)

\* Strand count is derived from cable count and connector capacity.
StrandCountMatchesCableCapacity ==
    done => totalStrands = cableCount * ConnectorCapacity

=============================================================================
