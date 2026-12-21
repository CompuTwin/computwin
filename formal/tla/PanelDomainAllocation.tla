------------------------ MODULE PanelDomainAllocation -------------------------
\* Independent domains interleave allocations against one physical occupancy
\* set. A face is identified by panel position and side, never by domain.
EXTENDS Naturals, FiniteSets
CONSTANTS PositionsPerPanel, DownstreamConnections, UpstreamConnections
ASSUME /\ PositionsPerPanel \in Nat
       /\ DownstreamConnections \in Nat /\ UpstreamConnections \in Nat
VARIABLES allocation, pending, status
vars == <<allocation, pending, status>>
Positions == 1..PositionsPerPanel
Demands == ({"downstream"} \X (1..DownstreamConnections)) \cup
           ({"upstream"} \X (1..UpstreamConnections))
UsedPositions == {a[2] : a \in allocation}
Assigned == {a[1] : a \in allocation}
Feasible == Cardinality(Demands) <= PositionsPerPanel
Init == /\ allocation = {} /\ pending = Demands /\ status = "allocating"
Allocate(c, p) ==
    /\ status = "allocating" /\ c \in pending /\ p \in Positions \ UsedPositions
    /\ allocation' = allocation \cup {<<c, p>>}
    /\ pending' = pending \ {c}
    /\ UNCHANGED status
Accept == /\ status = "allocating" /\ pending = {}
          /\ status' = "accepted" /\ UNCHANGED <<allocation, pending>>
Reject == /\ status = "allocating" /\ pending # {} /\ UsedPositions = Positions
          /\ status' = "rejected" /\ UNCHANGED <<allocation, pending>>
Next == \/ \E c \in Demands, p \in Positions : Allocate(c,p)
        \/ Accept \/ Reject
Spec == Init /\ [][Next]_vars /\ WF_vars(Next)
TypeOK == /\ allocation \subseteq Demands \X Positions /\ pending \subseteq Demands
          /\ status \in {"allocating", "accepted", "rejected"}
DomainLocalCapacity == \A a, b \in allocation : a # b => a[1] # b[1]
NoPanelFaceReuse == \A a, b \in allocation : a # b => a[2] # b[2]
PendingConservation == pending = Demands \ Assigned
RouteCompleteness == status = "accepted" => Assigned = Demands
DecisionCorrect == /\ status = "accepted" => Feasible
                   /\ status = "rejected" => ~Feasible
Termination == <>(status # "allocating")
SuccessfulCompletion == Feasible => <>(status = "accepted")
InfeasibleRejection == ~Feasible => <>(status = "rejected")
=============================================================================
