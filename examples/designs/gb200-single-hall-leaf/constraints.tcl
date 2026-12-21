# In each 48U rack the original counts slots down from the top.
current_block rt_gb200sh_compute_rack {
    for {set t 0} {$t < 18} {incr t} {
        set_property RT_RACK_U [expr {48-$t}] [get_cells [format {computers[%d]/unit} $t]]
    }
    for {set s 0} {$s < 9} {incr s} {
        set_property RT_RACK_U [expr {30-$s}] [get_cells [format {trays[%d]/unit} $s]]
    }
    set_property RT_RACK_U 4 [get_cells panel]
}
current_block rt_gb200sh_leaf_rack {
    set_property RT_RACK_U 37 [get_cells panel]
    for {set l 0} {$l < 2} {incr l} {
        set_property RT_RACK_U [expr {36-$l}] [get_cells [format {leaves[%d]/unit} $l]]
    }
}
current_block rt_gb200sh_spine_rack {
    for {set s 0} {$s < 4} {incr s} {
        set_property RT_RACK_U [expr {48-$s}] [get_cells [format {spines[%d]/unit} $s]]
    }
}
current_block rt_gb200sh_row {
    foreach {group count origin} {racks 10 0 leaf_racks 16 6000} {
        for {set r 0} {$r < $count} {incr r} {
            set rack [get_cells [format {%s[%d]/unit} $group $r]]
            set_property RT_ROW [current_block] $rack
            set_property RT_POSITION_MM [list [expr {$origin+$r*600}] 0 0] $rack
        }
    }
}
current_block rt_gb200sh_spine_row {
    set_property RT_ROW [current_block] [get_cells rack]
}
current_block rt_gb200sh_hall {
    for {set p 0} {$p < 32} {incr p} {
        set_property RT_POSITION_MM [list 0 0 [expr {($p+1)*2400}]] [get_cells [format {planes[%d]/plane/spine_row/rack} $p]]
    }
}

# Lane p of every compute tray belongs to the public plane p.
for {set p 0} {$p < 32} {incr p} {
    set members [get_pins -regexp [format {^DC/HALL/rows\[0\]/row/racks\[[0-9]+\]/unit/computers\[[0-9]+\]/unit/uplink\[%d\]$} $p]]
    create_network_domain plane$p
    set_property RT_REACHABILITY_TERMINALS $members [get_domains plane$p]
}
