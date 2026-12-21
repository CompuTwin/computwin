# Two endpoint circuits and two switch traversals, plus at most one mesh link.
set d [create_network_domain group]
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^rack/chassis\[[0-7]\]/assembly/blades\[[0-7]\]/positions\[[01]\]/node/p\[[0-3]\]$}] $d
set_property RT_MAX_HOP_COUNT 7 $d
