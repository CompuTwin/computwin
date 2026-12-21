current_block dc_compute_rack {
    for {set c 0} {$c < 8} {incr c} {
        set_property RT_RACK_U [expr {1+$c*2}] [get_cells [format {computers[%d]/unit} $c]]
    }
    set_property RT_RACK_U 17 [get_cells switching]
    set_property RT_RACK_U 18 [get_cells panel]
}
current_block dc_leaf_rack {
    set_property RT_RACK_U 1 [get_cells panel]
    set_property RT_RACK_U 4 [get_cells switching]
}
current_block dc_spine_rack {
    set_property RT_RACK_U 1 [get_cells switching]
}
current_block dc_row {
    set count [llength [get_cells -regexp {^computes\[[0-9]+\]/unit$}]]
    for {set k 0} {$k < $count} {incr k} {
        set rack [get_cells [format {computes[%d]/unit} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
    }
    for {set p 0} {$p < 2} {incr p} {
        for {set l 0} {$l < ($count+7)/8} {incr l} {
            set rack [get_cells [format {planes[%d]/plane/leaves[%d]/unit} $p $l]]
            set_property RT_ROW [current_block] $rack
        }
    }
}
current_block dc_leaf_plane {
    set leaves [llength [get_cells -regexp {^leaves\[[0-9]+\]/unit$}]]
    for {set l 0} {$l < $leaves} {incr l} {
        set_property RT_POSITION_MM [list [expr {$l*600}] 0 0] [get_cells [format {leaves[%d]/unit} $l]]
    }
}
current_block dc_compute_fabric {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    # Every row reserves the same compute bay width, including the last partial row.
    set width 0
    while {[llength [get_cells [format {rows[0]/row/computes[%d]/unit} $width]]]} {incr width}
    for {set r 0} {$r < $rows} {incr r} {
        set row [format {rows[%d]/row} $r]
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells $row]
        set leaves 0
        while {[llength [get_cells [format {%s/planes[0]/plane/leaves[%d]/unit} $row $leaves]]]} {incr leaves}
        for {set p 0} {$p < 2} {incr p} {
            set_property RT_POSITION_MM [list [expr {($width+$p*$leaves)*600}] 0 [expr {$r*2400}]] [get_cells [format {%s/planes[%d]/plane} $row $p]]
        }
    }
}
current_block dc_spine_row {
    set count [llength [get_cells -regexp {^spines\[[0-9]+\]/unit$}]]
    for {set s 0} {$s < $count} {incr s} {
        set rack [get_cells [format {spines[%d]/unit} $s]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$s*600}] 0 0] $rack
    }
}
current_block dc_hall {
    set r 0
    while {[llength [get_cells [format {compute_budget/rows[%d]/row} $r]]]} {
        incr r
    }
    for {set p 0} {$p < 2} {incr p} {
        set_property RT_POSITION_MM [list 0 0 [expr {($r+$p)*2400}]] [get_cells [format {planes[%d]/plane/spine_row} $p]]
    }
}

# Every compute tray contributes its exact uplink to each public plane.
set rack_count [llength [get_cells -regexp {^DC/HALL/compute_budget/rows\[[0-9]+\]/row/computes\[[0-9]+\]/unit$}]]
foreach p {0 1} {
    set pins [get_pins -regexp [format {^DC/HALL/compute_budget/rows\[[0-9]+\]/row/computes\[[0-9]+\]/unit/computers\[[0-7]\]/unit/uplink\[%d\]$} $p]]
    if {[llength $pins] != 8*$rack_count} {
        for {set r 0} {[llength [get_cells [format {DC/HALL/compute_budget/rows[%d]/row} $r]]]} {incr r} {
            set row [format {DC/HALL/compute_budget/rows[%d]/row} $r]
            for {set k 0} {[llength [get_cells [format {%s/computes[%d]/unit} $row $k]]]} {incr k} {
                for {set c 0} {$c < 8} {incr c} {
                    set computer [format {%s/computes[%d]/unit/computers[%d]/unit} $row $k $c]
                    if {![llength [get_pins [format {%s/uplink[%d]} $computer $p]]]} {
                        error "missing exact Ethernet terminal on $computer plane $p"
                    }
                }
            }
        }
        error "unexpected number of Ethernet terminals on plane $p"
    }
    create_network_domain plane$p
    set_property RT_REACHABILITY_TERMINALS $pins [get_domains plane$p]
    # Source max_hop_count includes port and crossbar traversal.
    set_property RT_MAX_HOP_COUNT 12 [get_domains plane$p]
    set_property RT_PLANE_FROM_DOMAIN [get_domains plane$p] [create_plane plane$p]
}
set iso_c [create_contract independent_planes]
set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $iso_c
set_property RT_CONTRACT_DISJOINT {switch cable} $iso_c

# The hall budget spans every compute row, including a partially populated last row.
set racks [get_cells -regexp {^DC/HALL/compute_budget/rows\[[0-9]+\]/row/computes\[[0-9]+\]/unit$}]
set_property RT_POWER_MEMBERS $racks [get_cells DC/HALL/compute_budget]
set_property RT_MAX_POWER_MILLIWATTS 200000000000 [get_cells DC/HALL/compute_budget]
