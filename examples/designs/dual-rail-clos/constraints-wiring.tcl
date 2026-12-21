# Wiring rules (RT-ARCH-812 finding 9): the leaf-to-spine pattern of each plane, checked against
# the built connections, not against reachability. Leaf L port p (the leaf's up[p]) must reach
# spine p of the plane's row on that spine's down[L]: the shuffle's `landing[8*l + s]` is spine s
# port l. Ports are numbered by the pins selected here, in natural order: d is the leaf's ordinal
# and p its up port's; the map "p; d" is the to-device ordinal (the spine) and the to-port ordinal
# (the leaf). A crossed trunk leg is a wiring_mismatch even without a plane contract.
foreach {plane row} {a 0 b 1} {
    set rule [create_wiring_rule trunks_$plane]
    set_property RT_WIRING_FROM [get_pins -regexp [format {^hall/rows\[[01]\]/row/leaf_racks\[[0-3]\]/rack/leaf_%s/up\[[0-7]\]$} $plane]] $rule
    set_property RT_WIRING_TO [get_pins -regexp [format {^hall/rows\[%d\]/row/spine_rack/spines\[[0-7]\]/spine/down\[[0-7]\]$} $row]] $rule
    set_property RT_WIRING_PATTERN full_bipartite $rule
    set_property RT_WIRING_MAP {p; d} $rule
}
