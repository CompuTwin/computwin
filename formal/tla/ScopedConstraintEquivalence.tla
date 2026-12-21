-------------------- MODULE ScopedConstraintEquivalence --------------------
\* Formal replacement for the retired `stage_a_law.rs` flat-Tcl differential
\* check: models hierarchical `current_block` scoped Tcl obligation & domain
\* folding over a shared module DAG (`crates/fabric-engine/src/build/scoped.rs`,
\* `crates/fabric-engine/src/build/scoped/evaluation_capture.rs`, and
\* `crates/fabric-engine/src/constraint_blocks.rs`).
\*
\* The module hierarchy is a true 3-module DAG (`Top`, `Pod`, `Leaf`):
\*   - `Top` places `"pod0" : Pod`, `"pod1" : Pod`, and `"mgmt" : Leaf`
\*   - `Pod` places `"r0" : Leaf` and `"r1" : Leaf`
\* yielding 5 leaf instance paths and 3 placed base terms of `Leaf`
\* (`"leaf_pod0"`, `"leaf_pod1"`, `"leaf_mgmt"`) plus an unplaced 0-count base
\* term (`"leaf_unused"`).
\*
\* Safety invariants verified by TLC:
\*   - `FoldEqualsExpandedInstances`: Evaluating obligations and scoped domains
\*     once per module scope in the DAG, deduplicating placement contexts, and
\*     projecting across `context_edge` placements yields the exact same
\*     effective obligation (including root-over-block / explicit-over-default
\*     override and explicit conflict detection) and domain membership on every
\*     leaf instance path as flat per-instance expansion.
\*   - `SpecializedCoverageSoundness`: Specializing an authored block `B` into
\*     derived definitions `{B_1, ..., B_k}` (`M@[h]`) preserves authored clause
\*     equivalence iff `{B_1, ..., B_k}` partition `placed_terms(B)` and every
\*     `B_i` carries the projected clause.
EXTENDS Naturals, FiniteSets, Sequences

Values == {"V1", "V2"}
PodCells == {"pod0", "pod1"}
LeafInPodCells == {"r0", "r1"}

LeafPaths == {
    <<"pod0", "r0">>,
    <<"pod0", "r1">>,
    <<"pod1", "r0">>,
    <<"pod1", "r1">>,
    <<"mgmt">>
}

PlacedLeafTerms == {"leaf_pod0", "leaf_pod1", "leaf_mgmt"}
UnplacedLeafTerms == {"leaf_unused"}
AllLeafTerms == PlacedLeafTerms \cup UnplacedLeafTerms

\* Representative ScopedSets selectors at `Top` and `Pod`.
RootTargetSets == {
    {},
    {<<"pod0", "r0">>},
    {<<"pod0", "r0">>, <<"pod0", "r1">>},
    {<<"pod0", "r0">>, <<"pod1", "r0">>, <<"mgmt">>}
}

PodTargetSets == {
    {},
    {"r0"},
    {"r0", "r1"}
}

\* -------------------------------------------------------------------------
\* Effective obligation lattice:
\*   - Explicit (`is_default = FALSE`) overrides Default (`is_default = TRUE`)
\*     across root and block scopes.
\*   - Equal Explicit singleton values coalesce; unequal Explicit values yield
\*     `"Conflict"`.
\*   - Root Default overrides inner block Default when neither scope writes an
\*     Explicit clause.
\* -------------------------------------------------------------------------
UnconstrainedObl == [kind |-> "Unconstrained", val |-> "None"]
ConflictObl == [kind |-> "Conflict", val |-> "None"]

MakeObl(isDefault, val) ==
    [kind |-> IF isDefault THEN "Default" ELSE "Explicit", val |-> val]

FlipValue(v) == IF v = "V1" THEN "V2" ELSE "V1"

MergeObligations(outer, inner) ==
    IF outer.kind = "Conflict" \/ inner.kind = "Conflict"
    THEN ConflictObl
    ELSE IF outer.kind = "Unconstrained"
         THEN inner
         ELSE IF inner.kind = "Unconstrained"
              THEN outer
              ELSE IF outer.kind = "Explicit" /\ inner.kind = "Default"
                   THEN outer
                   ELSE IF outer.kind = "Default" /\ inner.kind = "Explicit"
                        THEN inner
                        ELSE IF outer.kind = "Explicit" /\ inner.kind = "Explicit"
                             THEN IF outer.val = inner.val
                                  THEN outer
                                  ELSE ConflictObl
                             ELSE outer

\* Authored clause menus at Top, Pod, and Leaf.
RootClauseUniverse ==
    { [targets |-> {}, obl |-> UnconstrainedObl, includeChildDomains |-> inc] :
        inc \in BOOLEAN }
    \cup
    { [targets             |-> ts,
       obl                 |-> MakeObl(def, v),
       includeChildDomains |-> inc] :
        ts \in RootTargetSets \ {{}}, def \in BOOLEAN, v \in Values, inc \in BOOLEAN }

PodClauseUniverse ==
    { [targets |-> {}, obl |-> UnconstrainedObl] }
    \cup
    { [targets |-> ts, obl |-> MakeObl(def, v)] :
        ts \in PodTargetSets \ {{}}, def \in BOOLEAN, v \in Values }

LeafClauseUniverse ==
    { UnconstrainedObl }
    \cup
    { MakeObl(def, v) : def \in BOOLEAN, v \in Values }

\* Domain roles: when `Top` includes child domains, child block domains become
\* included pieces of `"top:fabric"` rather than standalone claims; otherwise
\* each block's local domain remains an independent scoped claim.
FoldDomainRole(includeChildDomains, depth) ==
    IF includeChildDomains
    THEN IF depth = 2
         THEN {"claim:top:fabric", "piece:pod:d_pod", "piece:leaf:d_leaf"}
         ELSE {"claim:top:fabric", "piece:leaf:d_leaf"}
    ELSE IF depth = 2
         THEN {"claim:pod:d_pod", "claim:leaf:d_leaf"}
         ELSE {"claim:leaf:d_leaf"}

\* -------------------------------------------------------------------------
\* Top-down DAG context folding & deduplication (no flat path enumeration)
\* -------------------------------------------------------------------------
ProjectRootToPod(rClause, podCell) ==
    [ rCell \in LeafInPodCells |->
        IF <<podCell, rCell>> \in rClause.targets
        THEN rClause.obl
        ELSE UnconstrainedObl ]

PodFactAtCell(rClause, pClause, podCell) ==
    LET fromTop == ProjectRootToPod(rClause, podCell)
    IN [
        relObls |-> [ rCell \in LeafInPodCells |->
            MergeObligations(
                fromTop[rCell],
                IF rCell \in pClause.targets THEN pClause.obl ELSE UnconstrainedObl) ],
        includeChildDomains |-> rClause.includeChildDomains
       ]

\* Deduplicate `Pod` placement contexts: merge `"pod0"` and `"pod1"` when their
\* projected relative facts are equal, summing their placement weights.
BuildPodContexts(rClause, pClause) ==
    LET f0 == PodFactAtCell(rClause, pClause, "pod0")
        f1 == PodFactAtCell(rClause, pClause, "pod1")
    IN IF f0 = f1
       THEN <<[fact |-> f0, weight |-> 2, edges |-> {"pod0", "pod1"}]>>
       ELSE <<[fact |-> f0, weight |-> 1, edges |-> {"pod0"}],
              [fact |-> f1, weight |-> 1, edges |-> {"pod1"}]>>

\* Incoming `context_edge` contributions to `Leaf` from deduplicated `Pod`
\* placement contexts plus `Top`'s direct `"mgmt"` edge.
RawLeafArrivals(podCtxs, rClause, lClause) ==
    LET podEdges ==
            UNION {
                { [ edge   |-> <<"Pod", idx, rCell>>,
                    weight |-> podCtxs[idx].weight,
                    fact   |-> [
                        obl     |-> MergeObligations(podCtxs[idx].fact.relObls[rCell], lClause),
                        domains |-> FoldDomainRole(podCtxs[idx].fact.includeChildDomains, 2)
                    ] ] : rCell \in LeafInPodCells } :
                idx \in DOMAIN podCtxs
            }
        mgmtObl ==
            MergeObligations(
                IF <<"mgmt">> \in rClause.targets THEN rClause.obl ELSE UnconstrainedObl,
                lClause)
        mgmtEdge == {
            [ edge   |-> <<"Top", 1, "mgmt">>,
              weight |-> 1,
              fact   |-> [
                  obl     |-> mgmtObl,
                  domains |-> FoldDomainRole(rClause.includeChildDomains, 1)
              ] ]
        }
    IN podEdges \cup mgmtEdge

RECURSIVE SumArrivalWeights(_)
SumArrivalWeights(arrivals) ==
    IF arrivals = {}
    THEN 0
    ELSE LET a == CHOOSE x \in arrivals : TRUE
         IN a.weight + SumArrivalWeights(arrivals \ {a})

\* Canonical deduplicated `Leaf` placement contexts (`placement_context` +
\* incoming `context_edge` set).
BuildLeafContexts(podCtxs, rClause, lClause) ==
    LET arrivals == RawLeafArrivals(podCtxs, rClause, lClause)
        distinctFacts == { a.fact : a \in arrivals }
    IN {
        [ fact   |-> f,
          weight |-> SumArrivalWeights({ a \in arrivals : a.fact = f }),
          edges  |-> { a.edge : a \in { x \in arrivals : x.fact = f } } ] :
        f \in distinctFacts
       }

\* Follow `context_edge` links from `Top` through `Pod` (if depth 2) to `Leaf`.
LookupFoldedLeafPath(podCtxs, leafCtxs, path) ==
    IF Len(path) = 1
    THEN LET ctx == CHOOSE c \in leafCtxs : <<"Top", 1, path[1]>> \in c.edges
         IN ctx.fact
    ELSE LET podIdx == CHOOSE i \in DOMAIN podCtxs : path[1] \in podCtxs[i].edges
             ctx == CHOOSE c \in leafCtxs : <<"Pod", podIdx, path[2]>> \in c.edges
         IN ctx.fact

\* -------------------------------------------------------------------------
\* Independent flat per-instance oracle (expands every instance prefix)
\* -------------------------------------------------------------------------
FlatExpandedObligation(rClause, pClause, lClause, path) ==
    LET topHit == IF path \in rClause.targets THEN rClause.obl ELSE UnconstrainedObl
        podHit ==
            IF Len(path) = 2
               /\ path \in { <<podCell, rCell>> :
                    podCell \in PodCells, rCell \in pClause.targets }
            THEN pClause.obl
            ELSE UnconstrainedObl
        leafHit == lClause
    IN MergeObligations(MergeObligations(topHit, podHit), leafHit)

FlatExpandedDomains(rClause, path) ==
    IF rClause.includeChildDomains
    THEN IF Len(path) = 2
         THEN {"claim:top:fabric", "piece:pod:d_pod", "piece:leaf:d_leaf"}
         ELSE {"claim:top:fabric", "piece:leaf:d_leaf"}
    ELSE IF Len(path) = 2
         THEN {"claim:pod:d_pod", "claim:leaf:d_leaf"}
         ELSE {"claim:leaf:d_leaf"}

\* -------------------------------------------------------------------------
\* Specialized derived block definitions `M@[h]` (`Leaf@[h_1..h_k]`)
\* -------------------------------------------------------------------------
ProjectedClauseFor(lClause, mode) ==
    CASE mode = "Projected" -> lClause
      [] mode = "Dropped"   -> UnconstrainedObl
      [] mode = "Mutated"   ->
            IF lClause.kind = "Unconstrained"
            THEN MakeObl(FALSE, "V1")
            ELSE [lClause EXCEPT !.val = FlipValue(lClause.val)]

SpecializationCandidates(lClause) == {
    \* 1. Valid 1-block identity cover.
    <<[terms |-> {"leaf_pod0", "leaf_pod1", "leaf_mgmt"},
       clause |-> ProjectedClauseFor(lClause, "Projected")]>>,
    \* 2. Valid 2-block specialization (`Leaf@[pod]` and `Leaf@[mgmt]`).
    <<[terms |-> {"leaf_pod0", "leaf_pod1"},
       clause |-> ProjectedClauseFor(lClause, "Projected")],
      [terms |-> {"leaf_mgmt"},
       clause |-> ProjectedClauseFor(lClause, "Projected")]>>,
    \* 3. Valid 3-block full specialization.
    <<[terms |-> {"leaf_pod0"},
       clause |-> ProjectedClauseFor(lClause, "Projected")],
      [terms |-> {"leaf_pod1"},
       clause |-> ProjectedClauseFor(lClause, "Projected")],
      [terms |-> {"leaf_mgmt"},
       clause |-> ProjectedClauseFor(lClause, "Projected")]>>,
    \* 4. Invalid: partial coverage omits placed term `"leaf_mgmt"`.
    <<[terms |-> {"leaf_pod0", "leaf_pod1"},
       clause |-> ProjectedClauseFor(lClause, "Projected")]>>,
    \* 5. Invalid: overlapping derived scopes both claim `"leaf_pod1"`.
    <<[terms |-> {"leaf_pod0", "leaf_pod1"},
       clause |-> ProjectedClauseFor(lClause, "Projected")],
      [terms |-> {"leaf_pod1", "leaf_mgmt"},
       clause |-> ProjectedClauseFor(lClause, "Projected")]>>,
    \* 6. Invalid: empty phantom derived scope `B_2 = {}`.
    <<[terms |-> {"leaf_pod0", "leaf_pod1", "leaf_mgmt"},
       clause |-> ProjectedClauseFor(lClause, "Projected")],
      [terms |-> {},
       clause |-> ProjectedClauseFor(lClause, "Projected")]>>,
    \* 7. Invalid: derived scope claims unplaced 0-count base term `"leaf_unused"`.
    <<[terms |-> {"leaf_pod0", "leaf_pod1"},
       clause |-> ProjectedClauseFor(lClause, "Projected")],
      [terms |-> {"leaf_mgmt", "leaf_unused"},
       clause |-> ProjectedClauseFor(lClause, "Projected")]>>,
    \* 8. Invalid: valid partition, but `B_2` drops the projected clause.
    <<[terms |-> {"leaf_pod0", "leaf_pod1"},
       clause |-> ProjectedClauseFor(lClause, "Projected")],
      [terms |-> {"leaf_mgmt"},
       clause |-> ProjectedClauseFor(lClause, "Dropped")]>>,
    \* 9. Invalid: valid partition, but `B_2` mutates the projected clause value.
    <<[terms |-> {"leaf_pod0", "leaf_pod1"},
       clause |-> ProjectedClauseFor(lClause, "Projected")],
      [terms |-> {"leaf_mgmt"},
       clause |-> ProjectedClauseFor(lClause, "Mutated")]>>
}

\* Procedural specialization checker (mirrors `verify_installation_clauses` in
\* `crates/fabric-engine/src/model_store/physical.rs`).
PartitionsPlacedTerms(defs) ==
    /\ Len(defs) > 0
    /\ \A i \in DOMAIN defs :
        /\ defs[i].terms # {}
        /\ defs[i].terms \subseteq PlacedLeafTerms
    /\ \A i, j \in DOMAIN defs :
        i < j => defs[i].terms \cap defs[j].terms = {}
    /\ UNION { defs[i].terms : i \in DOMAIN defs } = PlacedLeafTerms

AllDerivedCarryProjectedClause(defs, authoredObl) ==
    \A i \in DOMAIN defs : defs[i].clause = authoredObl

CheckerAdmitsSpecialization(defs, authoredObl) ==
    /\ PartitionsPlacedTerms(defs)
    /\ AllDerivedCarryProjectedClause(defs, authoredObl)

\* Independent operational definition of authored-clause equivalence across all
\* base terms (placed and unplaced):
\*   - Every active derived definition binds at least one live placed instance
\*     and binds zero unplaced 0-count base terms.
\*   - Every placed base term `t \in PlacedLeafTerms` is bound to a unique
\*     specialized module definition (multiplicity = 1) and evaluates the exact
\*     pre-specialization authored obligation `authoredObl`.
PreservesAuthoredClauseEquivalence(defs, authoredObl) ==
    /\ Len(defs) > 0
    /\ \A i \in DOMAIN defs :
        /\ (defs[i].terms \cap PlacedLeafTerms) # {}
        /\ (defs[i].terms \cap UnplacedLeafTerms) = {}
    /\ \A t \in PlacedLeafTerms :
        LET owners == { i \in DOMAIN defs : t \in defs[i].terms }
        IN /\ Cardinality(owners) = 1
           /\ LET idx == CHOOSE i \in owners : TRUE
              IN defs[idx].clause = authoredObl

\* -------------------------------------------------------------------------
\* State variables and multi-stage verification transitions
\* -------------------------------------------------------------------------
VARIABLES
    rootClause,
    podClause,
    leafClause,
    podContexts,
    leafContexts,
    derivedDefs,
    specAccepted,
    flatSnapshot,
    phase

vars == <<
    rootClause,
    podClause,
    leafClause,
    podContexts,
    leafContexts,
    derivedDefs,
    specAccepted,
    flatSnapshot,
    phase
>>

EmptyFlatSnapshot == [
    p \in LeafPaths |-> [obl |-> UnconstrainedObl, domains |-> {}]
]

Init ==
    /\ rootClause \in RootClauseUniverse
    /\ podClause \in PodClauseUniverse
    /\ leafClause \in LeafClauseUniverse
    /\ podContexts = <<>>
    /\ leafContexts = {}
    /\ derivedDefs = <<>>
    /\ specAccepted = FALSE
    /\ flatSnapshot = EmptyFlatSnapshot
    /\ phase = "Authored"

FoldContexts ==
    /\ phase = "Authored"
    /\ LET pCtxs == BuildPodContexts(rootClause, podClause)
           lCtxs == BuildLeafContexts(pCtxs, rootClause, leafClause)
       IN /\ podContexts' = pCtxs
          /\ leafContexts' = lCtxs
    /\ phase' = "ContextsFolded"
    /\ UNCHANGED <<rootClause, podClause, leafClause, derivedDefs, specAccepted, flatSnapshot>>

SpecializeBlock ==
    /\ phase = "ContextsFolded"
    /\ \E cand \in SpecializationCandidates(leafClause) :
        /\ derivedDefs' = cand
        /\ specAccepted' = CheckerAdmitsSpecialization(cand, leafClause)
    /\ phase' = "Specialized"
    /\ UNCHANGED <<rootClause, podClause, leafClause, podContexts, leafContexts, flatSnapshot>>

CompareFlatExpansion ==
    /\ phase = "Specialized"
    /\ flatSnapshot' = [ p \in LeafPaths |-> [
        obl     |-> FlatExpandedObligation(rootClause, podClause, leafClause, p),
        domains |-> FlatExpandedDomains(rootClause, p)
       ] ]
    /\ phase' = "Verified"
    /\ UNCHANGED <<
        rootClause, podClause, leafClause, podContexts,
        leafContexts, derivedDefs, specAccepted
       >>

Done ==
    /\ phase = "Verified"
    /\ UNCHANGED vars

ProgressNext ==
    \/ FoldContexts
    \/ SpecializeBlock
    \/ CompareFlatExpansion

Next ==
    \/ FoldContexts
    \/ SpecializeBlock
    \/ CompareFlatExpansion
    \/ Done

Spec == Init /\ [][Next]_vars /\ WF_vars(ProgressNext)

\* -------------------------------------------------------------------------
\* Safety invariants and temporal termination
\* -------------------------------------------------------------------------
RECURSIVE SumLeafContextWeights(_)
SumLeafContextWeights(ctxs) ==
    IF ctxs = {}
    THEN 0
    ELSE LET c == CHOOSE x \in ctxs : TRUE
         IN c.weight + SumLeafContextWeights(ctxs \ {c})

PodWeightSum(ctxs) ==
    IF Len(ctxs) = 0
    THEN 0
    ELSE IF Len(ctxs) = 1
         THEN ctxs[1].weight
         ELSE ctxs[1].weight + ctxs[2].weight

TypeOK ==
    /\ rootClause \in RootClauseUniverse
    /\ podClause \in PodClauseUniverse
    /\ leafClause \in LeafClauseUniverse
    /\ phase \in {"Authored", "ContextsFolded", "Specialized", "Verified"}
    /\ specAccepted \in BOOLEAN
    /\ DOMAIN flatSnapshot = LeafPaths

\* Evaluating obligations once per module scope in the DAG and projecting across
\* `context_edge` placements yields the exact same effective obligation set and
\* scoped domain set on every leaf instance path as flat per-instance evaluation,
\* while conserving exact instance counts across deduplicated contexts.
FoldEqualsExpandedInstances ==
    /\ (phase \in {"ContextsFolded", "Specialized", "Verified"} =>
        /\ PodWeightSum(podContexts) = Cardinality(PodCells)
        /\ SumLeafContextWeights(leafContexts) = Cardinality(LeafPaths)
        /\ \A c \in leafContexts : c.weight >= 1
        /\ \A p \in LeafPaths :
            LET folded == LookupFoldedLeafPath(podContexts, leafContexts, p)
            IN /\ folded.obl = FlatExpandedObligation(rootClause, podClause, leafClause, p)
               /\ folded.domains = FlatExpandedDomains(rootClause, p))
    /\ (phase = "Verified" =>
        \A p \in LeafPaths :
            LookupFoldedLeafPath(podContexts, leafContexts, p) = flatSnapshot[p])

\* Specializing a block `B` with an authored clause into derived definitions
\* `{B_1, ..., B_k}` preserves authored clause equivalence iff `{B_1, ..., B_k}`
\* partition `placed_terms(B)` and every `B_i` carries the projected clause.
SpecializedCoverageSoundness ==
    (phase \in {"Specialized", "Verified"} /\ leafClause.kind # "Unconstrained") =>
        /\ (PreservesAuthoredClauseEquivalence(derivedDefs, leafClause)
            <=> (PartitionsPlacedTerms(derivedDefs)
                 /\ AllDerivedCarryProjectedClause(derivedDefs, leafClause)))
        /\ (specAccepted <=> PreservesAuthoredClauseEquivalence(derivedDefs, leafClause))

EventuallyVerified == <>(phase = "Verified")
=============================================================================
