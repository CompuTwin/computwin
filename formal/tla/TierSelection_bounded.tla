------------------------ MODULE TierSelection_bounded ------------------------
(* Bounded constants for TierSelection.tla (TLC .cfg files cannot spell
   tuple or record literals). *)
EXTENDS TierSelection

BoundedDemands == {<<6, 6>>, <<12, 2>>, <<5, 3>>}

BoundedLattices ==
    { <<1, 6, 1>>,   \* Auto (the bounded 1..MaxLeaf lattice)
      <<1, 5, 3>>,   \* stepped range {1, 4}
      <<3, 3, 1>>,   \* fixed count 3
      <<2, 5, 1>> }  \* ordinary range; lattices are <<min, max, step>>
=============================================================================
