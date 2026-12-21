--------------------------- MODULE GraphReachability ---------------------------
\* Bounded dual-homed fabric. Each compute has its OWN pair of leaves, so
\* inter-compute paths require spines. Domains are physically disjoint.
\* Two strand edges share each cable ID; a cable failure removes BOTH strands.
\* Device abstraction contracts switch crossbars, never compute forwarding.
EXTENDS Naturals, FiniteSets
CONSTANTS NumComputes, NumLeaves, NumSpines, NumDomains
ASSUME /\ NumComputes >= 2 /\ NumLeaves = 2 * NumComputes
       /\ NumSpines >= 2 /\ NumDomains > 0
Compute(d,c) == <<d, "compute", c>>
Leaf(d,l) == <<d, "leaf", l>>
Spine(d,s) == <<d, "spine", s>>
Domains == 1..NumDomains
ComputeNodes == {Compute(d,c) : d \in Domains, c \in 1..NumComputes}
LeafNodes == {Leaf(d,l) : d \in Domains, l \in 1..NumLeaves}
SpineNodes == {Spine(d,s) : d \in Domains, s \in 1..NumSpines}
Nodes == ComputeNodes \cup LeafNodes \cup SpineNodes
ComputeLeafCables == {<<Compute(d,c), Leaf(d,l)>> : d \in Domains,
    c \in 1..NumComputes, l \in 1..NumLeaves}
LocalCables == {c \in ComputeLeafCables : (c[2][3]+1) \div 2 = c[1][3]}
SpineCables == {<<Leaf(d,l), Spine(d,s)>> : d \in Domains,
    l \in 1..NumLeaves, s \in 1..NumSpines}
Cables == LocalCables \cup SpineCables
Edges == Cables \X {1,2}
VARIABLES failedCable, failedNodes
vars == <<failedCable, failedNodes>>
Init == \/ /\ failedCable = {} /\ failedNodes = {}
        \/ /\ failedCable \in {{c} : c \in Cables} /\ failedNodes = {}
        \/ /\ failedCable = {} /\ failedNodes \in {{n} : n \in LeafNodes \cup SpineNodes}
Next == UNCHANGED vars
Spec == Init /\ [][Next]_vars
AvailableEdges == {e \in Edges : e[1] \notin failedCable /\
    e[1][1] \notin failedNodes /\ e[1][2] \notin failedNodes}
Adjacent(u,v) == \E e \in AvailableEdges :
    (e[1][1] = u /\ e[1][2] = v) \/ (e[1][2] = u /\ e[1][1] = v)
RECURSIVE Walk(_,_,_)
Walk(source, reached, steps) == IF steps = 0 THEN reached ELSE
    Walk(source, reached \cup {v \in Nodes \ failedNodes :
        \E u \in reached : (u = source \/ u \notin ComputeNodes) /\ Adjacent(u,v)}, steps-1)
Reachable(source) == Walk(source, {source}, Cardinality(Nodes))
TypeOK == /\ failedCable \subseteq Cables /\ failedNodes \subseteq LeafNodes \cup SpineNodes
FailureScopeValid == Cardinality(failedCable) + Cardinality(failedNodes) <= 1
WholeCableFailure == \A c \in failedCable : \A strand \in {1,2} : <<c,strand>> \notin AvailableEdges
NoFailedNodeReachability == \A c \in ComputeNodes : Reachable(c) \cap failedNodes = {}
DomainIsolation == \A c \in ComputeNodes : \A n \in Reachable(c) : c[1] = n[1]
ComputeReachability == \A a,b \in ComputeNodes : a[1] = b[1] => b \in Reachable(a)
=============================================================================
