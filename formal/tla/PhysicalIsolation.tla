------------------------ MODULE PhysicalIsolation ------------------------
\* Bounded native full-isolation contract: each plane emits its own leaf
\* racks into disjoint physical slots, then trays attach only to that plane.
\* Rack populations may differ by plane. Switches are contracted into racks.
\* This does not model Fiddle policies, dedicated-row layouts, physical route
\* lengths, or the complete Rust pipeline. The historical fabric-expand
\* physical_isolation_contract.rs fixture has been retired; native domain
\* isolation regressions are separate implementation evidence.
EXTENDS Naturals, FiniteSets
CONSTANTS NumTrays, NumPlanes, NumLeafRacks, RackCountChoices
ASSUME /\ NumTrays \in Nat /\ NumTrays > 0
       /\ NumPlanes \in Nat /\ NumPlanes > 1
       /\ NumLeafRacks \in Nat /\ NumLeafRacks > 0
       /\ IsFiniteSet(RackCountChoices) /\ RackCountChoices # {}
       /\ RackCountChoices \subseteq Nat \ {0}
Trays == 0..(NumTrays-1)
Planes == 0..(NumPlanes-1)
Slots == 0..(NumLeafRacks-1)
VARIABLES rackCounts, nextPlane, cursor, placed, assignment, status
vars == <<rackCounts, nextPlane, cursor, placed, assignment, status>>
RECURSIVE Prefix(_)
Prefix(p) == IF p = 0 THEN 0 ELSE Prefix(p-1) + rackCounts[p-1]
Feasible == Prefix(NumPlanes) = NumLeafRacks
ExpectedRacks == UNION {{<<p,r,Prefix(p)+r>> : r \in 0..(rackCounts[p]-1)} : p \in Planes}
OwnedSlots(p) == {r[3] : r \in {r \in placed : r[1] = p}}
Destinations(p) == {assignment[t][p] : t \in Trays}
Init == /\ rackCounts \in [Planes -> RackCountChoices]
        /\ nextPlane = 0 /\ cursor = 0 /\ placed = {}
        /\ assignment = [t \in Trays |-> [p \in Planes |-> NumLeafRacks]]
        /\ status = "placing"
PlacePlane == /\ status = "placing" /\ nextPlane < NumPlanes
              /\ cursor + rackCounts[nextPlane] <= NumLeafRacks
              /\ placed' = placed \cup {<<nextPlane,r,cursor+r>> : r \in 0..(rackCounts[nextPlane]-1)}
              /\ cursor' = cursor + rackCounts[nextPlane]
              /\ nextPlane' = nextPlane + 1
              /\ UNCHANGED <<rackCounts,assignment,status>>
Accept == /\ status = "placing" /\ nextPlane = NumPlanes /\ cursor = NumLeafRacks
          /\ assignment' \in [Trays -> [Planes -> Slots]]
          /\ \A t \in Trays, p \in Planes : assignment'[t][p] \in OwnedSlots(p)
          /\ status' = "accepted"
          /\ UNCHANGED <<rackCounts,nextPlane,cursor,placed>>
Reject == /\ status = "placing"
          /\ (IF nextPlane < NumPlanes THEN cursor + rackCounts[nextPlane] > NumLeafRacks ELSE cursor # NumLeafRacks)
          /\ status' = "rejected"
          /\ UNCHANGED <<rackCounts,nextPlane,cursor,placed,assignment>>
Next == PlacePlane \/ Accept \/ Reject
Spec == Init /\ [][Next]_vars /\ WF_vars(Next)
TypeOK == /\ rackCounts \in [Planes -> RackCountChoices]
          /\ nextPlane \in 0..NumPlanes /\ cursor \in 0..NumLeafRacks
          /\ status \in {"placing","accepted","rejected"}
          /\ \A r \in placed : r[1] \in Planes /\ r[2] \in 0..(rackCounts[r[1]]-1) /\ r[3] \in Slots
          /\ assignment \in [Trays -> [Planes -> (Slots \cup {NumLeafRacks})]]
NoRackReuse == Cardinality({r[3] : r \in placed}) = Cardinality(placed)
ExactInventory == status = "accepted" => placed = ExpectedRacks /\ cursor = NumLeafRacks
AttachmentUsesOwnedRack == status = "accepted" =>
    \A t \in Trays, p \in Planes : assignment[t][p] \in OwnedSlots(p)
PlaneRackOwnership == status = "accepted" =>
    \A p,q \in Planes : p # q => Destinations(p) \cap Destinations(q) = {}
PerTrayRackDiversity == status = "accepted" =>
    \A t \in Trays : Cardinality({assignment[t][p] : p \in Planes}) = NumPlanes
DecisionCorrect == /\ status = "accepted" => Feasible
                   /\ status = "rejected" => ~Feasible
Termination == <>(status \in {"accepted","rejected"})
SuccessfulCompletion == Feasible => <>(status = "accepted")
InfeasibleRejection == ~Feasible => <>(status = "rejected")
=============================================================================
