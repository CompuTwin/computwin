# Device slots and rack origins reproduce the configured Clos layout.
current_block rt_clos_source_compute_rack {
    set_property RT_RACK_U 1 [get_cells panel]
    set nodes [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    for {set n 0} {$n < $nodes} {incr n} {
        set_property RT_RACK_U [expr {42-$n}] [get_cells [format {nodes[%d]/node} $n]]
    }
    set switches [llength [get_cells -regexp {^switches\[[0-9]+\]/switching$}]]
    for {set n 0} {$n < $switches} {incr n} {
        set_property RT_RACK_U [expr {34-$n}] [get_cells [format {switches[%d]/switching} $n]]
    }
}

current_block rt_clos_source_leaf_rack {
    set_property RT_RACK_U 42 [get_cells panel]
    set_property RT_RACK_U 41 [get_cells leaf]
}

current_block rt_clos_source_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}
current_block rt_clos_source_core_rack {
    set_property RT_RACK_U 42 [get_cells core]
}

current_block rt_clos_source_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set row [format {rows[%d]/row} $r]
        set racks 0
        while {[get_cells [format {%s/racks[%d]/rack} $row $racks]] ne {}} {incr racks}
        set z [expr {$r*2400}]
        for {set k 0} {$k < $racks} {incr k} {
            set rack [get_cells [format {%s/racks[%d]/rack} $row $k]]
            set_property RT_ROW [get_cells $row] $rack
            set_property RT_POSITION_MM [list [expr {$k*600}] 0 $z] $rack
        }
        set slot $racks
        for {set p 0} {$p < $planes} {incr p} {
            set leaves 0
            while {[get_cells [format {%s/planes[%d]/plane/racks[%d]/rack} $row $p $leaves]] ne {}} {incr leaves}
            for {set k 0} {$k < $leaves} {incr k} {
                set rack [get_cells [format {%s/planes[%d]/plane/racks[%d]/rack} $row $p $k]]
                set_property RT_ROW [get_cells $row] $rack
                set_property RT_POSITION_MM [list [expr {$slot*600}] 0 $z] $rack
                incr slot
            }
        }
    }
    for {set p 0} {$p < $planes} {incr p} {
        foreach tier {spine core} {
            set row [format {planes[%d]/plane/%s_row} $p $tier]
            set racks 0
            while {[get_cells [format {%s/racks[%d]/rack} $row $racks]] ne {}} {incr racks}
            set z [expr {($rows+$p+($tier eq "core" ? $planes : 0))*2400}]
            for {set k 0} {$k < $racks} {incr k} {
                set rack [get_cells [format {%s/racks[%d]/rack} $row $k]]
                set_property RT_ROW [get_cells $row] $rack
                set_property RT_POSITION_MM [list [expr {$k*600}] 0 $z] $rack
            }
        }
    }
}

# Each global plane uses one NIC on every compute. The physical isolation
# contract refers to these four existing domain names.
foreach p {0 1 2 3} {
    set domain [create_network_domain plane$p]
    set members [get_pins -glob [format {DC/HALL/rows\[*\]/row/racks\[*\]/rack/nodes\[*\]/node/p\[%d\]} $p]]
    set_property RT_REACHABILITY_TERMINALS $members $domain
    set_property RT_PLANE_FROM_DOMAIN $domain [create_plane plane$p]
}
set contract [create_contract independent_planes]
set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $contract
set_property RT_CONTRACT_DISJOINT {switch cable} $contract
