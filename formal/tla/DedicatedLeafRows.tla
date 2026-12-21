------------------------ MODULE DedicatedLeafRows ------------------------
\* RT-ARCH-108: bounded model of the dedicated leaf-row obligation checker
\* (crates/fabric-trust/src/leaf_rows.rs).
\*
\* The authored relation assigns planes to dedicated leaf rows. Admission
\* requires the row groups to be nonempty, in range, disjoint, and to cover
\* every plane exactly once. The checker then scans tier-0 routers one at a
\* time. Each router has a resolved plane, a typed physical Row, and a typed
\* Rack. A router binds its plane's authored row to its physical row; a
\* conflicting binding, a physical row bound by two authored rows, or a rack
\* shared by two planes rejects. Finally every plane must own a router.
\*
\* The formal obligation from the ticket is
\*     \A p \in Planes : \E! r \in Rows : p \in r.planes
\*     \A leaf \in LeafRouters : leaf.row = PlaneRow[leaf.plane]
\* with full physical isolation. Physical rows carry no authored ordinal, so
\* PlaneRow is realized through an injective binding of authored rows to
\* physical rows. DecisionCorrect compares the incremental checker against
\* that declarative statement on every bounded state.
EXTENDS Naturals, FiniteSets
CONSTANTS NumPlanes, NumAuthoredRows, NumPhysicalRows, NumRouters, NumRacks
ASSUME /\ NumPlanes \in Nat /\ NumPlanes > 0
       /\ NumAuthoredRows \in Nat /\ NumAuthoredRows > 0
       /\ NumPhysicalRows \in Nat /\ NumPhysicalRows > 0
       /\ NumRouters \in Nat /\ NumRouters > 0
       /\ NumRacks \in Nat /\ NumRacks > 0
Planes == 0..(NumPlanes-1)
\* One extra ordinal models an out-of-range authored plane.
AuthoredPlanes == 0..NumPlanes
AuthoredRows == 0..(NumAuthoredRows-1)
PhysicalRows == 0..(NumPhysicalRows-1)
Routers == 0..(NumRouters-1)
Racks == 0..(NumRacks-1)
NoRow == NumPhysicalRows
NoPlane == NumPlanes

VARIABLES groups, routerPlane, routerRow, routerRack,
          phase, next, binding, rackPlane, covered
vars == <<groups, routerPlane, routerRow, routerRack,
          phase, next, binding, rackPlane, covered>>

\* Authored relation admission, stated per defect class.
EmptyGroup == \E r \in AuthoredRows : groups[r] = {}
OutOfRange == \E r \in AuthoredRows : ~(groups[r] \subseteq Planes)
DuplicatePlane == \E r, s \in AuthoredRows : r # s /\ groups[r] \cap groups[s] # {}
MissingPlane == ~(Planes \subseteq UNION {groups[r] : r \in AuthoredRows})
RelationValid == ~EmptyGroup /\ ~OutOfRange /\ ~DuplicatePlane /\ ~MissingPlane
PlaneRow(p) == CHOOSE r \in AuthoredRows : p \in groups[r]

\* Declarative obligation, independent of the scan order and bindings.
Covered == \A p \in Planes : \E i \in Routers : routerPlane[i] = p
RackIsolation == \A i, j \in Routers :
    routerRack[i] = routerRack[j] => routerPlane[i] = routerPlane[j]
RowBijection == \E f \in [AuthoredRows -> PhysicalRows] :
    /\ \A r, s \in AuthoredRows : r # s => f[r] # f[s]
    /\ \A i \in Routers : routerRow[i] = f[PlaneRow(routerPlane[i])]
FormalObligation == RelationValid /\ Covered /\ RackIsolation /\ RowBijection

\* Checker admission of the authored relation, stated procedurally and
\* separately from the declarative RelationValid above.
CheckerAdmits ==
    /\ \A r \in AuthoredRows : groups[r] # {} /\ groups[r] \subseteq Planes
    /\ \A r, s \in AuthoredRows : r < s => groups[r] \cap groups[s] = {}
    /\ \A p \in Planes : \E r \in AuthoredRows : p \in groups[r]

\* Incremental checker step for router `i`.
RouterOk(i) ==
    LET p == routerPlane[i]
        r == PlaneRow(p)
        row == routerRow[i]
        rack == routerRack[i]
    IN /\ binding[r] \in {NoRow, row}
       /\ \A s \in AuthoredRows : s # r => binding[s] # row
       /\ rackPlane[rack] \in {NoPlane, p}

Init == /\ groups \in [AuthoredRows -> SUBSET AuthoredPlanes]
        /\ routerPlane \in [Routers -> Planes]
        /\ routerRow \in [Routers -> PhysicalRows]
        /\ routerRack \in [Routers -> Racks]
        /\ phase = "relation"
        /\ next = 0
        /\ binding = [r \in AuthoredRows |-> NoRow]
        /\ rackPlane = [k \in Racks |-> NoPlane]
        /\ covered = {}

AdmitRelation == /\ phase = "relation" /\ CheckerAdmits
                 /\ phase' = "scan"
                 /\ UNCHANGED <<groups, routerPlane, routerRow, routerRack,
                                next, binding, rackPlane, covered>>
RejectRelation == /\ phase = "relation" /\ ~CheckerAdmits
                  /\ phase' = "rejected"
                  /\ UNCHANGED <<groups, routerPlane, routerRow, routerRack,
                                 next, binding, rackPlane, covered>>
ScanRouter == /\ phase = "scan" /\ next < NumRouters /\ RouterOk(next)
              /\ binding' = [binding EXCEPT ![PlaneRow(routerPlane[next])] = routerRow[next]]
              /\ rackPlane' = [rackPlane EXCEPT ![routerRack[next]] = routerPlane[next]]
              /\ covered' = covered \cup {routerPlane[next]}
              /\ next' = next + 1
              /\ UNCHANGED <<groups, routerPlane, routerRow, routerRack, phase>>
RejectRouter == /\ phase = "scan" /\ next < NumRouters /\ ~RouterOk(next)
                /\ phase' = "rejected"
                /\ UNCHANGED <<groups, routerPlane, routerRow, routerRack,
                               next, binding, rackPlane, covered>>
Finish == /\ phase = "scan" /\ next = NumRouters /\ covered = Planes
          /\ phase' = "accepted"
          /\ UNCHANGED <<groups, routerPlane, routerRow, routerRack,
                         next, binding, rackPlane, covered>>
RejectUncovered == /\ phase = "scan" /\ next = NumRouters /\ covered # Planes
                   /\ phase' = "rejected"
                   /\ UNCHANGED <<groups, routerPlane, routerRow, routerRack,
                                  next, binding, rackPlane, covered>>
Next == AdmitRelation \/ RejectRelation \/ ScanRouter \/ RejectRouter
        \/ Finish \/ RejectUncovered
Spec == Init /\ [][Next]_vars /\ WF_vars(Next)

TypeOK == /\ groups \in [AuthoredRows -> SUBSET AuthoredPlanes]
          /\ routerPlane \in [Routers -> Planes]
          /\ routerRow \in [Routers -> PhysicalRows]
          /\ routerRack \in [Routers -> Racks]
          /\ phase \in {"relation", "scan", "accepted", "rejected"}
          /\ next \in 0..NumRouters
          /\ binding \in [AuthoredRows -> PhysicalRows \cup {NoRow}]
          /\ rackPlane \in [Racks -> Planes \cup {NoPlane}]
          /\ covered \subseteq Planes
\* Bindings stay injective while scanning.
BindingInjective == \A r, s \in AuthoredRows :
    r # s /\ binding[r] # NoRow => binding[r] # binding[s]
\* Every accepted router lies in the row bound to its plane's authored row.
AcceptedRowOwnership == phase = "accepted" =>
    \A i \in Routers : routerRow[i] = binding[PlaneRow(routerPlane[i])]
AcceptedRelationValid == phase = "accepted" => RelationValid
DecisionCorrect == /\ phase = "accepted" => FormalObligation
                   /\ phase = "rejected" => ~FormalObligation
Termination == <>(phase \in {"accepted", "rejected"})
=============================================================================
