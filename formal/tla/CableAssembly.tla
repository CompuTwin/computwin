---------------------------- MODULE CableAssembly ----------------------------
\* RT-ARCH-105 bounded contract for passive multi-ended cable assemblies.
\*
\* TLC enumerates every strand map from the positions of one common face to
\* the positions of its duplex branch faces, together with every set of
\* authored breakout declarations, and checks the decision boundary:
\*
\*   - an assembly is accepted only for an exact, capacity-conserving strand
\*     bijection whose declared legs equal the legs it actually carries;
\*   - a leg exists only where one catalogued active Tx/Rx pair of the common
\*     face lands whole on one branch's active pair, so the leg count never
\*     follows the strand or branch count;
\*   - the assembly owns no connector mate key (binary mate keys keep exactly
\*     two ends), and failing its one shared segment removes every leg once.
\*
\* Corresponds to: crates/fabric-model/src/cable_assembly.rs
\*                 crates/fabric-engine/src/verilog_harness.rs

EXTENDS Integers, FiniteSets, Sequences

CONSTANTS
    CommonPositions,     \* physical positions of the common face
    ActivePairs,         \* sequence of <<tx, rx>> common positions (catalog)
    Branches             \* duplex branch faces; each has positions 1 (tx) and 2 (rx)

VARIABLES
    strandMap,           \* common position -> <<branch, branch position>>
    declared,            \* authored breakout legs <<pair index, branch>>
    accepted,
    legs,                \* accepted logical legs <<pair index, branch>>
    cutFailed,           \* legs failed by cutting the single assembly segment
    mateKeyEnds,         \* connector mate-key ends contributed by the assembly
    done

vars == <<strandMap, declared, accepted, legs, cutFailed, mateKeyEnds, done>>

\* Catalog profiles substituted for ActivePairs by the configurations.
FullyActivePairs == << <<1, 3>>, <<2, 4>> >>
PartlyUnusedPairs == << <<1, 4>>, <<2, 5>> >>

BranchPositions == {1, 2}
BranchEnds == Branches \X BranchPositions
PairIndex == 1..Len(ActivePairs)
LegSpace == PairIndex \X Branches

Injective(m) == \A p1, p2 \in CommonPositions : p1 # p2 => m[p1] # m[p2]
Onto(m) == {m[p] : p \in CommonPositions} = BranchEnds
Conserving(m) == Injective(m) /\ Onto(m)

Tx(i) == ActivePairs[i][1]
Rx(i) == ActivePairs[i][2]

\* A common active pair is split when its two positions reach two branches.
Split(m) == \E i \in PairIndex : m[Tx(i)][1] # m[Rx(i)][1]

\* With a bijection, an unsplit pair occupies both positions of one branch,
\* which is exactly that branch's single active pair.
Carried(m) == {<<i, m[Tx(i)][1]>> : i \in PairIndex}

Admissible(m, d) == Conserving(m) /\ ~Split(m) /\ d = Carried(m)

Init ==
    \E m \in [CommonPositions -> BranchEnds], d \in SUBSET LegSpace :
        LET ok == Admissible(m, d) IN
            /\ strandMap = m
            /\ declared = d
            /\ accepted = ok
            /\ legs = IF ok THEN Carried(m) ELSE {}
            /\ cutFailed = IF ok THEN Carried(m) ELSE {}
            /\ mateKeyEnds = {}
            /\ done = TRUE

Next == UNCHANGED vars

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ strandMap \in [CommonPositions -> BranchEnds]
    /\ declared \subseteq LegSpace
    /\ accepted \in BOOLEAN
    /\ legs \subseteq LegSpace
    /\ cutFailed \subseteq LegSpace
    /\ mateKeyEnds = {}
    /\ done \in BOOLEAN

\* Acceptance is exactly an exact bijection with declared = carried legs.
AcceptedIffAdmissible ==
    done => (accepted <=> Admissible(strandMap, declared))

\* Published legs are exactly the authored declarations (stated without
\* Admissible, so weakening the declared = carried check is caught here).
AcceptedLegsAreDeclared ==
    done /\ accepted => legs = declared

\* Every position of every face belongs to exactly one strand.
AcceptedIsCapacityConserving ==
    done /\ accepted => Conserving(strandMap)

\* Each leg is one whole common active pair on one branch's active pair.
LegsAreWholeActivePairs ==
    done /\ accepted =>
        \A leg \in legs :
            /\ strandMap[Tx(leg[1])] = <<leg[2], 1>> \/ strandMap[Tx(leg[1])] = <<leg[2], 2>>
            /\ strandMap[Rx(leg[1])][1] = leg[2]

\* Active lanes never follow strand or branch count.
LegCountIsActivePairCount ==
    done /\ accepted => Cardinality(legs) = Len(ActivePairs)

\* No two legs share a common pair or a branch.
LegsAreDisjoint ==
    done /\ accepted =>
        \A l1, l2 \in legs : l1 # l2 => l1[1] # l2[1] /\ l1[2] # l2[2]

\* Failing the one assembly segment removes every leg exactly once.
CutRemovesEveryLegOnce ==
    done => cutFailed = legs

\* The assembly never contributes a singleton or N-ended mate key.
NoAssemblyMateKey ==
    mateKeyEnds = {}

\* Rejected candidates publish nothing.
RejectedPublishesNothing ==
    done /\ ~accepted => legs = {} /\ cutFailed = {}

Termination == <>done
=============================================================================
