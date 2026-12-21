---------------------- MODULE PanelBalanceEnforcement ----------------------
\* RT-ARCH-114 non-vacuity model. A designer nondeterministically declares a
\* panel (counts, catalog widths, wiring) and an allocator routes connections
\* through it. Neither invariant is imposed on Init: the declaration starts
\* unset and allocations start empty, so each property holds only because of
\* its own enforcement guard. check_panel_balance_semantics.py removes each
\* guard separately and requires TLC to find a counterexample to exactly the
\* corresponding invariant, and requires a witness that routed states are
\* reachable.
EXTENDS Integers, FiniteSets, Sequences, PanelBalanceSemantics

CONSTANTS MaxPositions, Widths, MaxRoutes

VARIABLES decl, routes
evars == <<decl, routes, alloc>>

NoDecl == [present |-> FALSE, duplicate |-> FALSE, front |-> 0, back |-> 0,
           fpairs |-> Unknown, bpairs |-> Unknown, wiring |-> "none", fanout |-> 0]

EInit == /\ decl = NoDecl
         /\ routes = 0
         /\ alloc = {}

Declare(f, b, fw, bw, w, k) ==
    /\ ~decl.present
    /\ LET d == [present |-> TRUE, duplicate |-> FALSE, front |-> f, back |-> b,
                 fpairs |-> fw, bpairs |-> bw, wiring |-> w, fanout |-> k]
       IN /\ GeometryOK(d)
          /\ f * fw = b * bw                       \* E4 enforcement guard
          /\ decl' = d
    /\ UNCHANGED <<routes, alloc>>

FrontFree(p) == <<"front", p>> \notin Populated(alloc)
BackFree(p) == <<"back", p>> \notin Populated(alloc)

Route(p, q) ==
    /\ decl.present /\ routes < MaxRoutes
    /\ p \in 0..(decl.front - 1) /\ FrontFree(p)
    /\ q \in 0..(decl.back - 1) /\ BackFree(q)
    /\ q \in Partners(decl, <<"front", p>>)       \* R4 enforcement guard
    /\ alloc' = alloc \cup {[id |-> routes, ends |-> <<<<"dev">>, <<"front", p>>>>],
                            [id |-> -1 - routes, ends |-> <<<<"back", q>>, <<"remote">>>>]}
    /\ routes' = routes + 1
    /\ UNCHANGED decl

ENext ==
    \/ \E f, b \in 1..MaxPositions, fw, bw \in Widths,
          w \in {"straight", "reverse", "breakout"}, k \in 1..MaxPositions :
          Declare(f, b, fw, bw, w, k)
    \/ \E p, q \in 0..(MaxPositions - 1) : Route(p, q)

ESpec == EInit /\ [][ENext]_evars

DeclaredE4 == decl.present => E4Holds(decl, alloc)
AllocatedR4 == R4Holds(decl, alloc)
\* Witness: violated exactly when TLC reaches a declared panel with two routes.
NoTwoRoutes == ~(decl.present /\ routes >= 2)
=============================================================================
