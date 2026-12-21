# Plane contract (RT-ARCH-742). The two rails are the planes already declared as reachability
# domains, so their members are derived: nothing lists a leaf or a spine, and the management
# host's landing on spine 0 of each row needs no special case. No switch, cable or lane may be
# in both planes. A trunk leg that lands on the other plane's spine makes that spine shared
# (a plane that claims a link also claims the switch at the link's far end).
foreach plane {a b} {
    set p [create_plane rail_$plane]
    set_property RT_PLANE_FROM_DOMAIN [get_domains plane_$plane] $p
}
set c [create_contract dual_rail]
set_property RT_CONTRACT_PLANES   [get_planes -glob {rail_*}] $c
set_property RT_CONTRACT_DISJOINT {switch crossbar cable lane} $c
# Every pair of endpoints stays connected on at least one rail, and no single element (switch,
# crossbar, cable, assembly or lane) takes out both rails for any pair. A trunk or a leaf still
# loses its own rail for the pairs behind it: the contract calls that degraded, not a single point
# of failure.
set_property RT_CONTRACT_MIN_PLANES      1 $c
set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c
