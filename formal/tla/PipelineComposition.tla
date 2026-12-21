-------------------------- MODULE PipelineComposition -------------------------
\* Abstract lowering contract, not a proof of the Rust pipeline. Tier sizing is
\* checked separately in IntentExpansion. Identities and strand multiplicity
\* are carried through separate stages; graph crossbars are explicit additions.
\* Candidate faults exercise rejection; a feasible, uncorrupted candidate MUST
\* reach acceptance, so rejecting every input cannot satisfy this specification.
EXTENDS Naturals, FiniteSets
CONSTANTS NumEndpoints, Nics, NumSwitches, PortsPerSwitch, FaultModes
ASSUME /\ NumEndpoints > 0 /\ Nics > 0 /\ NumSwitches > 0 /\ PortsPerSwitch > 1
       /\ NumEndpoints * Nics <= NumSwitches * PortsPerSwitch
       /\ FaultModes # {}
       /\ FaultModes \subseteq {"none", "drop_vertex", "drop_strand", "rewire"}
Requested == 1..NumEndpoints
Switches == 1..NumSwitches
Nic(e,n) == <<"nic",e,n>>
Port(s,p) == <<"port",s,p>>
Bar(s) == <<"bar",s>>
NicIds == {Nic(e,n) : e \in Requested, n \in 1..Nics}
PortIds == {Port(s,p) : s \in Switches, p \in 1..PortsPerSwitch}
Bars == {Bar(s) : s \in Switches}
Destination(e,n) == LET ordinal == (e-1)*Nics+n-1 IN
    Port((ordinal \div PortsPerSwitch)+1, (ordinal % PortsPerSwitch)+1)
ExpectedConnections == {<<Nic(e,n),Destination(e,n)>> : e \in Requested, n \in 1..Nics}
ExpectedCableEdges == {<<c[1],c[2],strand>> : c \in ExpectedConnections, strand \in {1,2}}
CrossbarEdges == {<<Port(s,p),Bar(s),0>> : s \in Switches, p \in 1..PortsPerSwitch}
ExpectedVertices == NicIds \cup PortIds \cup Bars
ExpectedEdges == ExpectedCableEdges \cup CrossbarEdges
VARIABLES stage, fault, resolved, devices, connections, vertices, edges, totalVertices, totalEdges
vars == <<stage,fault,resolved,devices,connections,vertices,edges,totalVertices,totalEdges>>
Init == /\ stage = "input" /\ fault \in FaultModes
        /\ resolved = {} /\ devices = {} /\ connections = {}
        /\ vertices = {} /\ edges = {} /\ totalVertices = 0 /\ totalEdges = 0
Resolve == /\ stage = "input" /\ stage' = "resolved" /\ resolved' = Requested
           /\ UNCHANGED <<fault,devices,connections,vertices,edges,totalVertices,totalEdges>>
Materialize == /\ stage = "resolved" /\ stage' = "materialized"
              /\ devices' = {Nic(e,n) : e \in resolved, n \in 1..Nics} \cup PortIds
              /\ connections' = {<<Nic(e,n),Destination(e,n)>> : e \in resolved, n \in 1..Nics}
              /\ UNCHANGED <<fault,resolved,vertices,edges,totalVertices,totalEdges>>
DecodeCandidate ==
    /\ stage = "materialized" /\ stage' = "candidate"
    /\ vertices' = IF fault = "drop_vertex" THEN (devices \cup Bars) \ {Nic(1,1)} ELSE devices \cup Bars
    /\ LET cableEdges == {<<c[1],c[2],strand>> : c \in connections, strand \in {1,2}}
           faulty == CASE fault = "drop_strand" -> cableEdges \ {<<Nic(1,1),Destination(1,1),1>>}
                       [] fault = "rewire" -> (cableEdges \ {<<Nic(1,1),Destination(1,1),1>>}) \cup {<<Nic(1,1),Nic(1,1),1>>}
                       [] OTHER -> cableEdges
       IN edges' = faulty \cup CrossbarEdges
    /\ totalVertices' = Cardinality(vertices') /\ totalEdges' = Cardinality(edges')
    /\ UNCHANGED <<fault,resolved,devices,connections>>
Validate == /\ stage = "candidate"
            /\ stage' = IF vertices = ExpectedVertices /\ edges = ExpectedEdges THEN "accepted" ELSE "rejected"
            /\ UNCHANGED <<fault,resolved,devices,connections,vertices,edges,totalVertices,totalEdges>>
Next == Resolve \/ Materialize \/ DecodeCandidate \/ Validate
Spec == Init /\ [][Next]_vars /\ WF_vars(Next)
StageIdentity == /\ stage # "input" => resolved = Requested
                /\ stage \in {"materialized","candidate","accepted","rejected"} =>
                     /\ devices = NicIds \cup PortIds /\ connections = ExpectedConnections
ExactGraph == stage = "accepted" => vertices = ExpectedVertices /\ edges = ExpectedEdges
ExactCounts == stage \in {"candidate","accepted","rejected"} =>
    /\ totalVertices = Cardinality(vertices) /\ totalEdges = Cardinality(edges)
DecisionCorrect == /\ stage = "accepted" => fault = "none"
                   /\ stage = "rejected" => fault # "none"
Termination == <>(stage \in {"accepted","rejected"})
SuccessfulCompletion == fault = "none" => <>(stage = "accepted")
CorruptRejection == fault # "none" => <>(stage = "rejected")
=============================================================================
