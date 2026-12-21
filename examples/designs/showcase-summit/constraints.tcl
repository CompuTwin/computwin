# Original Summit placement (examples/showcase/summit/summit.intent.yaml): row r
# sits at z = r x 2400 mm with its 24 compute racks along x at the 600 mm rack
# pitch, followed by leaf plane 0 then leaf plane 1 (11 racks each). Hall plane
# p places its spine row at z = (24+p) x 2400 mm and its core row at
# z = (26+p) x 2400 mm. Top-down slots normalized to bottom-up rack units;
# device and connector XYZ stay unknown.
current_block rt_scl_compute_rack {
    set_property RT_RACK_U 42 [get_cells panel]
    set nodes [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    for {set n 0} {$n < $nodes} {incr n} {
        set_property RT_RACK_U [expr {42-2*($n+1)}] [get_cells [format {nodes[%d]/node} $n]]
    }
}

current_block rt_scl_leaf_rack {
    set_property RT_RACK_U 42 [get_cells panel]
    set_property RT_RACK_U 41 [get_cells leaf]
}

current_block rt_scl_planar_row {
    set racks [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $racks} {incr k} {
        set rack [get_cells [format {racks[%d]/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
    set slot $racks
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    for {set p 0} {$p < $planes} {incr p} {
        for {set l 0} {[get_cells [format {planes[%d]/plane/leaf_racks[%d]/rack} $p $l]] ne {}} {incr l} {
            set rack [get_cells [format {planes[%d]/plane/leaf_racks[%d]/rack} $p $l]]
            set_property RT_ROW [current_block] $rack
            set_property RT_POSITION_MM [list [expr {$slot*600}] 0 0] $rack
            incr slot
        }
    }
}

current_block rt_scl_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}

current_block rt_scl_spine_row {
    set racks [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $racks} {incr k} {
        set rack [get_cells [format {racks[%d]/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
}

current_block rt_scl_core_rack {
    set_property RT_RACK_U 42 [get_cells core]
}

current_block rt_scl_core_row {
    set racks [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set k 0} {$k < $racks} {incr k} {
        set rack [get_cells [format {racks[%d]/rack} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
}

current_block rt_scl_planar_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set row [get_cells [format {rows[%d]/row} $r]]
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] $row
    }
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    for {set p 0} {$p < $planes} {incr p} {
        set plane [format {planes[%d]/plane} $p]
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$p)*2400}]] [get_cells $plane/spine_row]
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$planes+$p)*2400}]] [get_cells $plane/core_row]
    }
}

# The original declares two fully isolated planes and no explicit domain.
# Each plane is its own reachability domain: NIC p of every computer.
foreach p {0 1} {
    create_network_domain plane$p
    set_property RT_REACHABILITY_TERMINALS [get_pins -glob [format {DC/HALL/rows\[*\]/row/racks\[*\]/rack/nodes\[*\]/node/p\[%d\]} $p]] [get_domains plane$p]
}
