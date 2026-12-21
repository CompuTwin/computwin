--------------------------- MODULE ExpansionPipeline ---------------------------
\* Bounded abstract allocator: allocate remaining NICs to free same-plane ports.
\* Valid output is derived by actions, never assumed in Init. This models the
\* allocation contract; Rust conformance tests must separately check lowering.
EXTENDS Naturals, FiniteSets
CONSTANTS NumSources, NumTargets, NicsPerSource, PortsPerTarget, Planes
ASSUME /\ NumSources \in Nat /\ NumTargets \in Nat
       /\ NicsPerSource \in Nat \ {0} /\ PortsPerTarget \in Nat \ {0}
       /\ Planes \in Nat \ {0}
VARIABLES connections, pending, status
vars == <<connections, pending, status>>
AllSrcPorts == (1..NumSources) \X (1..NicsPerSource)
AllDstPorts == (1..NumTargets) \X (1..PortsPerTarget)
SourcePlane(sp) == ((sp[2] - 1) % Planes) + 1
TargetPlane(dp) == ((dp[1] - 1) % Planes) + 1
UsedSources == {c[1] : c \in connections}
UsedTargets == {c[2] : c \in connections}
Eligible(sp) == {dp \in AllDstPorts \ UsedTargets : TargetPlane(dp) = SourcePlane(sp)}
Feasible == \A plane \in 1..Planes :
    Cardinality({sp \in AllSrcPorts : SourcePlane(sp) = plane}) <=
    Cardinality({dp \in AllDstPorts : TargetPlane(dp) = plane})
Init == /\ connections = {} /\ pending = AllSrcPorts /\ status = "allocating"
Allocate(sp, dp) ==
    /\ status = "allocating" /\ sp \in pending /\ dp \in Eligible(sp)
    /\ connections' = connections \cup {<<sp, dp>>}
    /\ pending' = pending \ {sp}
    /\ UNCHANGED status
Accept == /\ status = "allocating" /\ pending = {}
          /\ status' = "accepted" /\ UNCHANGED <<connections, pending>>
Reject == /\ status = "allocating" /\ \E sp \in pending : Eligible(sp) = {}
          /\ status' = "rejected" /\ UNCHANGED <<connections, pending>>
Next == \/ \E sp \in AllSrcPorts, dp \in AllDstPorts : Allocate(sp, dp)
        \/ Accept \/ Reject
Spec == Init /\ [][Next]_vars /\ WF_vars(Next)
TypeOK == /\ connections \subseteq AllSrcPorts \X AllDstPorts
          /\ pending \subseteq AllSrcPorts
          /\ status \in {"allocating", "accepted", "rejected"}
PortAllocationUniqueness == \A a, b \in connections : a # b => a[1] # b[1]
DstPortUniqueness == \A a, b \in connections : a # b => a[2] # b[2]
PendingConservation == pending = AllSrcPorts \ UsedSources
NicCoverage == status = "accepted" => UsedSources = AllSrcPorts
PlaneIsolation == \A c \in connections : SourcePlane(c[1]) = TargetPlane(c[2])
NonEmptyOutput == status = "accepted" /\ AllSrcPorts # {} => connections # {}
DecisionCorrect == /\ status = "accepted" => Feasible
                   /\ status = "rejected" => ~Feasible
Termination == <>(status # "allocating")
SuccessfulCompletion == Feasible => <>(status = "accepted")
InfeasibleRejection == ~Feasible => <>(status = "rejected")
=============================================================================
