# Original Dragonfly placement (LUMI): group g sits in hall column g%4 and
# row g/4 (the source's rows_per_hall is its group column count). Group
# pitch is (16 compute + 32 router racks + 1 gap) x 600 mm, row pitch
# 2400 mm, rack pitch 600 mm. Group g holds 2978/24 computers, plus one
# for the lowest 2978%24 groups by default. The population manifest puts both
# extra computers in group 23. Each group uses 8-computer racks followed by
# its own router racks. Top-down slots normalized to bottom-up rack
# units; device and connector XYZ stay unknown.
current_block rt_sdf_compute_rack {
    set nodes [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    set_property RT_RACK_U 41 [get_cells panel]
    for {set n 0} {$n < $nodes} {incr n} {
        set_property RT_RACK_U [expr {41-2*($n+1)}] [get_cells [format {nodes[%d]/node} $n]]
    }
}

current_block rt_sdf_switch_rack {
    set_property RT_RACK_U 40 [get_cells panel]
    set_property RT_RACK_U 39 [get_cells group]
}

current_block rt_sdf_group {
    set slot 0
    foreach collection {racks switches} {
        set count [llength [get_cells -regexp [format {^%s\[[0-9]+\]/rack$} $collection]]]
        for {set i 0} {$i < $count} {incr i} {
            set rack [get_cells [format {%s[%d]/rack} $collection $i]]
            set_property RT_POSITION_MM [list [expr {$slot*600}] 0 0] $rack
            incr slot
        }
    }
}

current_block rt_sdf_hall {
    set groups [llength [get_cells -regexp {^groups\[[0-9]+\]/group$}]]
    for {set g 0} {$g < $groups} {incr g} {
        set group [get_cells [format {groups[%d]/group} $g]]
        set_property RT_POSITION_MM [list [expr {($g%4)*29400}] 0 [expr {($g/4)*2400}]] $group
    }
}

# One reachability domain holds every computer NIC.
create_network_domain fabric
set_property RT_REACHABILITY_TERMINALS [get_pins -glob {DC/HALL/groups\[*\]/group/racks\[*\]/rack/nodes\[*\]/node/p\[*\]}] [get_domains fabric]
