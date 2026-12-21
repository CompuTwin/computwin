----------------------- MODULE PanelBalanceSemantics -----------------------
\* RT-ARCH-114, semantics panel-balance/v1: two independent per-panel
\* predicates that the runtime checks E4 and R4 must each implement.
\*
\*   E4 (declared capacity conservation): the declared front schedule and the
\*      declared back schedule expose the same catalog-relative active-pair
\*      capacity. Populated faces must lie inside a declared face of a known
\*      panel. Cable allocation is never consulted.
\*
\*   R4 (route-allocation balance): every route-allocated termination (a
\*      panel face whose unique cable peer is equipment, i.e. a patch) has an
\*      allocated termination at a position the authored wiring maps it to on
\*      the opposite face. Declared active-pair capacity is never consulted.
\*      Missing wiring, absent or duplicate panels, and cables whose end count
\*      is not exactly two fail closed.
\*
\* Decl is one bounded panel declaration. Cables is a set of cable records;
\* each record carries a distinct identity and a sequence of ends. An end is
\* <<"dev">> (equipment), <<"remote">> (a face of another panel) or
\* <<side, position>> for a face of the panel under test.
\*
\* This spec checks the predicates over an incremental allocation so TLC
\* explores intermediate states, and evaluates each predicate when the
\* allocation is complete. It shares no code with the Rust implementation.
EXTENDS Integers, FiniteSets, Sequences

CONSTANTS Decl, Cables

Unknown == -1
Sides == {"front", "back"}
Opp(s) == IF s = "front" THEN "back" ELSE "front"
Ends(c) == {c.ends[i] : i \in 1..Len(c.ends)}
IsLocal(e) == e[1] \in Sides
IsPanelEnd(e) == IsLocal(e) \/ e = <<"remote">>
Cap(d, s) == IF s = "front" THEN d.front ELSE d.back

\* Every populated local face (any cable end) of the given allocation.
Populated(cs) == {e \in UNION {Ends(c) : c \in cs} : IsLocal(e)}

\* Local faces whose unique cable peer is equipment.
Patched(cs) == {e \in Populated(cs) :
    \E c \in cs : /\ Len(c.ends) = 2
                  /\ e \in Ends(c)
                  /\ \E o \in Ends(c) : o # e /\ o = <<"dev">>}

GeometryOK(d) ==
    /\ d.front > 0 /\ d.back > 0
    /\ CASE d.wiring = "straight" -> d.front = d.back
         [] d.wiring = "reverse"  -> d.front = d.back
         [] d.wiring = "breakout" -> d.fanout >= 1 /\ d.back = d.front * d.fanout
         [] OTHER                 -> FALSE

\* Opposite-face positions that the authored wiring maps face e to.
Partners(d, e) ==
    IF e[1] = "front"
    THEN CASE d.wiring = "straight" -> {e[2]}
           [] d.wiring = "reverse"  -> {d.front - 1 - e[2]}
           [] d.wiring = "breakout" -> {e[2] * d.fanout + o : o \in 0..(d.fanout - 1)}
           [] OTHER                 -> {}
    ELSE CASE d.wiring = "straight" -> {e[2]}
           [] d.wiring = "reverse"  -> {d.front - 1 - e[2]}
           [] d.wiring = "breakout" -> {e[2] \div d.fanout}
           [] OTHER                 -> {}

E4Holds(d, cs) ==
    /\ d.present
    /\ ~d.duplicate
    /\ d.fpairs # Unknown /\ d.bpairs # Unknown
    /\ \A e \in Populated(cs) : e[2] < Cap(d, e[1])
    /\ d.front * d.fpairs = d.back * d.bpairs

R4Holds(d, cs) ==
    /\ ~d.duplicate
    /\ \A c \in cs : (\E e \in Ends(c) : IsPanelEnd(e)) => Len(c.ends) = 2
    /\ \A e \in Patched(cs) :
        /\ d.present
        /\ GeometryOK(d)
        /\ e[2] < Cap(d, e[1])
        /\ \E q \in Partners(d, e) : <<Opp(e[1]), q>> \in Populated(cs)

VARIABLES alloc
vars == <<alloc>>

Init == alloc = {}
Add(c) == /\ c \in Cables \ alloc
          /\ alloc' = alloc \cup {c}
Next == \E c \in Cables : Add(c)
Spec == Init /\ [][Next]_vars

Complete == alloc = Cables
TypeOK == alloc \subseteq Cables
E4AtCompletion == Complete => E4Holds(Decl, alloc)
R4AtCompletion == Complete => R4Holds(Decl, alloc)
=============================================================================
