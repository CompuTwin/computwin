------------------------- MODULE SimulationTransition -------------------------
\* RT-ARCH-054 / RT-PRD-SIM-001: bounded refinement contract for packet and
\* chaos simulation over checked GraphIR.
\*
\* A run is bound to a source graph digest, a scenario, an explicit seed, a
\* timing policy, one aggregation window and one reachability domain. The run
\* is executed twice from the same inputs (a replay). Events carry an identity
\* that is either a typed persisted identity or a reconstructed path/name. An
\* unseeded run draws entropy and a wall-clock timing policy draws a tick
\* offset, so neither is reproducible. The independent decision may accept a
\* run that claims reproducibility only if both executions produced identical
\* events and statistics from typed identities, and every aggregate states its
\* exact window and domain.

EXTENDS Naturals, FiniteSets, Sequences

CONSTANTS
    SeedChoices,      \* subset of {"S1", "S2", "Unseeded"}
    TimingChoices,    \* subset of {"FixedStep", "WallClock"}
    IdentityChoices,  \* subset of {"TypedPersisted", "PathReconstructed"}
    AggregatorChoices \* subset of {"WindowAndDomain", "Unlabelled"}

Seeds == {"S1", "S2", "Unseeded"}
Timings == {"FixedStep", "WallClock"}
IdentityModes == {"TypedPersisted", "PathReconstructed"}
Aggregators == {"WindowAndDomain", "Unlabelled"}

ASSUME /\ SeedChoices \subseteq Seeds /\ SeedChoices # {}
       /\ TimingChoices \subseteq Timings /\ TimingChoices # {}
       /\ IdentityChoices \subseteq IdentityModes /\ IdentityChoices # {}
       /\ AggregatorChoices \subseteq Aggregators /\ AggregatorChoices # {}

GraphDigest == "CheckedGraphDigest"
Scenario == "CableCutScenario"
Cables == {"CableA", "CableB"}
Domains == {"DomainHall1"}
\* A stated window is the <<start, stop>> tick interval; <<>> is unstated.
Window == <<0, 4>>
NoWindow == <<>>
Entropy == {0, 1}
Offsets == {0, 1}
NoTick == 99

\* Typed persisted identities and reconstructed path names are distinct
\* tagged values (tagging keeps them comparable to TLC).
TypedIdentity(cable) == <<"PersistedCable", cable>>
PathIdentity(cable) == <<"ReconstructedPath", cable>>

\* Deterministic event schedule of a seed, before timing and identity.
SeedCable(seed, entropy) ==
    CASE seed = "S1" -> "CableA"
      [] seed = "S2" -> "CableB"
      [] OTHER -> IF entropy = 0 THEN "CableA" ELSE "CableB"
SeedTick(seed) == IF seed = "S2" THEN 2 ELSE 1

Event(config, entropy, offset) ==
    LET cable == SeedCable(config.seed, entropy)
        tick == SeedTick(config.seed) + (IF config.timing = "WallClock" THEN offset ELSE 0)
    IN [identity |-> IF config.identity = "TypedPersisted"
                     THEN TypedIdentity(cable) ELSE PathIdentity(cable),
        tick |-> tick,
        domain |-> "DomainHall1"]

InWindow(event) == Window[1] <= event.tick /\ event.tick < Window[2]

Aggregate(config, events) ==
    LET counted == {i \in DOMAIN events : InWindow(events[i])}
    IN IF config.aggregator = "WindowAndDomain"
       THEN [window |-> Window, domain |-> "DomainHall1",
             graph |-> config.graph, failures |-> Cardinality(counted)]
       ELSE [window |-> NoWindow, domain |-> "Unstated",
             graph |-> config.graph, failures |-> Cardinality(counted)]

ConfigUniverse == [
    graph: {GraphDigest}, scenario: {Scenario}, seed: Seeds, timing: Timings,
    identity: IdentityModes, aggregator: Aggregators, window: {Window},
    domain: Domains, claimReproducible: BOOLEAN
]

VARIABLES phase, config, events1, events2, stats1, stats2, verdict
vars == <<phase, config, events1, events2, stats1, stats2, verdict>>

Init ==
    /\ phase = "configure"
    /\ config = [graph |-> GraphDigest, scenario |-> Scenario, seed |-> "Unseeded",
                 timing |-> "FixedStep", identity |-> "TypedPersisted",
                 aggregator |-> "WindowAndDomain", window |-> Window,
                 domain |-> "DomainHall1", claimReproducible |-> FALSE]
    /\ events1 = <<>>
    /\ events2 = <<>>
    /\ stats1 = [window |-> NoWindow, domain |-> "Unstated", graph |-> "None", failures |-> 0]
    /\ stats2 = stats1
    /\ verdict = "pending"

Configure ==
    /\ phase = "configure"
    /\ \E seed \in SeedChoices, timing \in TimingChoices,
          identity \in IdentityChoices, aggregator \in AggregatorChoices :
        config' = [config EXCEPT !.seed = seed, !.timing = timing,
                                 !.identity = identity, !.aggregator = aggregator,
                                 !.claimReproducible = TRUE]
    /\ phase' = "first"
    /\ UNCHANGED <<events1, events2, stats1, stats2, verdict>>

\* Each execution draws its own entropy and wall-clock offset; explicit seeds
\* and fixed-step timing ignore them.
ExecuteFirst ==
    /\ phase = "first"
    /\ \E entropy \in Entropy, offset \in Offsets :
        /\ events1' = <<Event(config, entropy, offset)>>
        /\ stats1' = Aggregate(config, <<Event(config, entropy, offset)>>)
    /\ phase' = "replay"
    /\ UNCHANGED <<config, events2, stats2, verdict>>

ExecuteReplay ==
    /\ phase = "replay"
    /\ \E entropy \in Entropy, offset \in Offsets :
        /\ events2' = <<Event(config, entropy, offset)>>
        /\ stats2' = Aggregate(config, <<Event(config, entropy, offset)>>)
    /\ phase' = "decide"
    /\ UNCHANGED <<config, events1, stats1, verdict>>

TypedEvents(events) ==
    \A i \in DOMAIN events : events[i].identity \in {TypedIdentity(c) : c \in Cables}

LabelledAggregate(stats) ==
    /\ stats.window = Window
    /\ stats.domain \in Domains
    /\ stats.graph = GraphDigest

\* The independent decision checks the declared policy and the evidence.
ReproducibleEvidence ==
    /\ config.seed # "Unseeded"
    /\ config.timing = "FixedStep"
    /\ config.graph = GraphDigest
    /\ TypedEvents(events1) /\ TypedEvents(events2)
    /\ LabelledAggregate(stats1) /\ LabelledAggregate(stats2)
    /\ events1 = events2
    /\ stats1 = stats2

Accept ==
    /\ phase = "decide"
    /\ config.claimReproducible
    /\ ReproducibleEvidence
    /\ verdict' = "accepted"
    /\ phase' = "done"
    /\ UNCHANGED <<config, events1, events2, stats1, stats2>>

Reject ==
    /\ phase = "decide"
    /\ ~ReproducibleEvidence
    /\ verdict' = "rejected"
    /\ phase' = "done"
    /\ UNCHANGED <<config, events1, events2, stats1, stats2>>

Done == phase = "done" /\ UNCHANGED vars

Next == Configure \/ ExecuteFirst \/ ExecuteReplay \/ Accept \/ Reject \/ Done

Spec == Init /\ [][Next]_vars /\ WF_vars(Next)

\* ------------------------------------------------------------------------
TypeOK ==
    /\ phase \in {"configure", "first", "replay", "decide", "done"}
    /\ config \in ConfigUniverse
    /\ verdict \in {"pending", "accepted", "rejected"}
    /\ Len(events1) <= 1 /\ Len(events2) <= 1

\* Identical checked graph, scenario, seed and timing policy produce identical
\* events and statistics.
AcceptedReplayIsIdentical ==
    verdict = "accepted" => events1 = events2 /\ stats1 = stats2

\* Explicit seeds and fixed-step timing are deterministic: any two
\* executions of the same declared policy agree before any decision.
SeededFixedStepRunsAreDeterministic ==
    phase \in {"decide", "done"} /\ config.seed # "Unseeded"
        /\ config.timing = "FixedStep"
    => events1 = events2 /\ stats1 = stats2

\* Every accepted aggregate states its exact window, domain and source graph.
AcceptedAggregatesStateWindowAndDomain ==
    verdict = "accepted" => LabelledAggregate(stats1) /\ LabelledAggregate(stats2)

\* Accepted events resolve typed persisted identities, never names.
AcceptedEventsAreTyped ==
    verdict = "accepted" => TypedEvents(events1) /\ TypedEvents(events2)

\* An unseeded, wall-clock, untyped or unlabelled run never becomes a
\* checked reproducible result.
ClaimedReproducibleRunsNeedExplicitPolicy ==
    verdict = "accepted" =>
        /\ config.seed # "Unseeded"
        /\ config.timing = "FixedStep"
        /\ config.identity = "TypedPersisted"
        /\ config.aggregator = "WindowAndDomain"

DecisionIsComplete ==
    phase = "done" => verdict \in {"accepted", "rejected"}

EventuallyDecided == <>(phase = "done")

\* Negative configuration: every explored run lacks explicit reproducibility
\* evidence, so every claimed-reproducible run is rejected.
EveryClaimedRunIsRejected ==
    phase = "done" => verdict = "rejected"
=============================================================================
