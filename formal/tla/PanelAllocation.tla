--------------------------- MODULE PanelAllocation ----------------------------
\* Incremental through-panel routing. Front/back occupancy is shared by all
\* connections. Models paired routing capacity, not physical cable geometry.
EXTENDS Naturals, FiniteSets
CONSTANTS NumPanels, PortsPerPanel, NumConnections
ASSUME /\ NumPanels \in Nat /\ PortsPerPanel \in Nat \ {0} /\ NumConnections \in Nat
VARIABLES allocation, pending, status
vars == <<allocation, pending, status>>
Panels == 1..NumPanels
Connections == 1..NumConnections
Positions == 1..PortsPerPanel
UsedFront(p) == {a[3] : a \in {x \in allocation : x[2] = p}}
UsedBack(p) == {a[4] : a \in {x \in allocation : x[2] = p}}
Assigned == {a[1] : a \in allocation}
Feasible == NumConnections <= NumPanels * PortsPerPanel
Init == /\ allocation = {} /\ pending = Connections /\ status = "allocating"
Allocate(c, p, f, b) ==
    /\ status = "allocating" /\ c \in pending
    /\ f \in Positions \ UsedFront(p) /\ b \in Positions \ UsedBack(p)
    /\ allocation' = allocation \cup {<<c, p, f, b>>}
    /\ pending' = pending \ {c}
    /\ UNCHANGED status
Accept == /\ status = "allocating" /\ pending = {}
          /\ status' = "accepted" /\ UNCHANGED <<allocation, pending>>
Reject == /\ status = "allocating" /\ pending # {}
          /\ \A p \in Panels : UsedFront(p) = Positions \/ UsedBack(p) = Positions
          /\ status' = "rejected" /\ UNCHANGED <<allocation, pending>>
Next == \/ \E c \in Connections, p \in Panels, f \in Positions, b \in Positions : Allocate(c,p,f,b)
        \/ Accept \/ Reject
Spec == Init /\ [][Next]_vars /\ WF_vars(Next)
TypeOK == /\ allocation \subseteq Connections \X Panels \X Positions \X Positions
          /\ pending \subseteq Connections
          /\ status \in {"allocating", "accepted", "rejected"}
NoPortReuse == \A a, b \in allocation : a # b =>
    /\ a[1] # b[1]
    /\ <<a[2], a[3]>> # <<b[2], b[3]>>
    /\ <<a[2], a[4]>> # <<b[2], b[4]>>
PanelCapacity == \A p \in Panels : Cardinality({a \in allocation : a[2] = p}) <= PortsPerPanel
PanelBalance == \A p \in Panels : Cardinality(UsedFront(p)) = Cardinality(UsedBack(p))
RouteCompleteness == status = "accepted" => Assigned = Connections
PendingConservation == pending = Connections \ Assigned
DecisionCorrect == /\ status = "accepted" => Feasible
                   /\ status = "rejected" => ~Feasible
Termination == <>(status # "allocating")
SuccessfulCompletion == Feasible => <>(status = "accepted")
InfeasibleRejection == ~Feasible => <>(status = "rejected")
=============================================================================
