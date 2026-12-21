# Bottom-up rack units from the configured Jupiter design.
current_block rt_jupiter_source_compute_rack {
    set_property RT_RACK_U 25 [get_cells panel]
    set nodes [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    for {set n 0} {$n < $nodes} {incr n} {
        set_property RT_RACK_U [expr {42-$n}] [get_cells [format {nodes[%d]/node} $n]]
    }
}

current_block rt_jupiter_source_leaf_rack {
    set_property RT_RACK_U 32 [get_cells panel]
    set leaves [llength [get_cells -regexp {^leaves\[[0-9]+\]/leaf$}]]
    for {set i 0} {$i < $leaves} {incr i} {
        set_property RT_RACK_U [expr {31-$i}] [get_cells [format {leaves[%d]/leaf} $i]]
    }
}

current_block rt_jupiter_source_spine_rack {
    set spines [llength [get_cells -regexp {^spines\[[0-9]+\]/spine$}]]
    for {set i 0} {$i < $spines} {incr i} {
        set_property RT_RACK_U [expr {42-$i}] [get_cells [format {spines[%d]/spine} $i]]
    }
}

current_block rt_jupiter_source_core_rack {
    set cores [llength [get_cells -regexp {^cores\[[0-9]+\]/core$}]]
    for {set i 0} {$i < $cores} {incr i} {
        set_property RT_RACK_U [expr {42-$i}] [get_cells [format {cores[%d]/core} $i]]
    }
}

# The hall owns the configured rack origins. The leaf rack follows the compute
# racks in each row. Spine rows precede core rows at the same 2400 mm pitch.
current_block rt_jupiter_source_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set row [format {rows[%d]/row} $r]
        set z [expr {$r*2400}]
        set racks 0
        while {[get_cells [format {%s/racks[%d]/rack} $row $racks]] ne {}} {incr racks}
        for {set k 0} {$k < $racks} {incr k} {
            set rack [get_cells [format {%s/racks[%d]/rack} $row $k]]
            set_property RT_POSITION_MM [list [expr {$k*600}] 0 $z] $rack
        }
        set_property RT_POSITION_MM [list [expr {$racks*600}] 0 $z] [get_cells $row/leaf_rack]
    }
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    for {set p 0} {$p < $planes} {incr p} {
        set plane [format {planes[%d]/plane} $p]
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$p)*2400}]] [get_cells $plane/spine_row/rack]
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$planes+$p)*2400}]] [get_cells $plane/core_row/rack]
    }
}

# The design declares these two global domains by name. Each NIC index
# selects the same plane across all compute racks.
foreach p {0 1} {
    set members [get_pins -glob [format {DC/HALL/rows\[*\]/row/racks\[*\]/rack/nodes\[*\]/node/p\[%d\]} $p]]
    set_property RT_REACHABILITY_TERMINALS $members [create_network_domain plane$p]
}
