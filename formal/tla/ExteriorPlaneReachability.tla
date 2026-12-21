--------------------- MODULE ExteriorPlaneReachability ---------------------
\* Two joined exterior-switch pairs, two left pods and one right pod per
\* pair, and two terminals per pod. Each transit cable is one failure unit.
\* Pod internals are collapsed to their intact path to a landing. A spare
\* lead from the first right pod is locally redundant until miswired.
EXTENDS Naturals, FiniteSets

Groups == 0..1
Sides == 0..1
Terminal(g, s, p, t) == <<g, s, p, t>>
Pin(g, s, n) == <<g, s, n>>
Terminals == {Terminal(g,s,p,t) : g \in Groups, s \in Sides,
                                  p \in 0..1, t \in 0..1}
             \ {Terminal(g,1,1,t) : g \in Groups, t \in 0..1}
Pins == {Pin(g,s,n) : g \in Groups, s \in Sides, n \in {1,3,13,14,15}}
Vertices == Terminals \cup Pins

Cable(g) == IF g = 0 THEN "bridges[0]/transit" ELSE "bridges[1]/transit"
NamedCut == Cable(0)
WitnessFrom == Terminal(0,0,0,0)
WitnessTo == Terminal(0,1,0,0)
ShortTo == Terminal(1,0,0,0)

VARIABLES failed, miswired
vars == <<failed, miswired>>
Init == /\ failed = "" /\ miswired = FALSE
Cut == /\ Init /\ failed' = NamedCut /\ UNCHANGED miswired
Miswire == /\ Init /\ miswired' = TRUE /\ UNCHANGED failed
Next == Cut \/ Miswire
Spec == Init /\ [][Next]_vars

LandingOf(t) == Pin(t[1],t[2],1 + 2 * t[3])
Leads == {<<t, LandingOf(t)>> : t \in Terminals}
SpareLanding == IF miswired THEN Pin(1,1,14) ELSE Pin(0,1,13)
Spare == {<<Pin(0,1,1), SpareLanding>>}
Crossbars == {<<p,q>> \in Pins \X Pins : p[1] = q[1] /\ p[2] = q[2]}
Transits == {<<Pin(g,0,15), Pin(g,1,15)>> : g \in {h \in Groups : Cable(h) # failed}}
Edges == Leads \cup Crossbars \cup Transits \cup Spare
RECURSIVE Walk(_,_,_)
Walk(edges, reached, steps) == IF steps = 0 THEN reached ELSE
    LET next == reached \cup
        {v \in Vertices : \E u \in reached : <<u,v>> \in edges \/ <<v,u>> \in edges}
    IN IF next = reached THEN reached ELSE Walk(edges, next, steps - 1)
Reachable(source) == Walk(Edges, {source}, Cardinality(Vertices))
Pairs == {{u,v} : u,v \in Terminals} \ {{u} : u \in Terminals}
Within == {pair \in Pairs : \A u,v \in pair : u[1] = v[1]}
Observed == LET reached == [u \in Terminals |-> Reachable(u)] IN
    {pair \in Pairs : \A u,v \in pair : v \in reached[u]}

\* Independent expected relation uses only declared group and pod side.
CutPairs == {pair \in Within : \E u,v \in pair : u[1] = 0 /\ u[2] # v[2]}
FailureScope == /\ failed \in {"", NamedCut} /\ ~(miswired /\ failed # "")
IntactPairs == Init => Observed = Within /\ Cardinality(Observed) = 30
SingleCutPairs == failed = NamedCut =>
    /\ Observed = Within \ CutPairs
    /\ Cardinality(Within \ Observed) = 8
    /\ <<Pin(0,0,15), Pin(0,1,15)>> \notin Transits
    /\ {WitnessFrom, WitnessTo} \in Within \ Observed
MiswiredPairs == miswired =>
    /\ Observed = Pairs
    /\ Cardinality(Observed \ Within) = 36
    /\ {WitnessFrom, ShortTo} \in Observed \ Within
=============================================================================
