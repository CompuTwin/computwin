current_block rt_greenfield_compute_rack {
    set_property RT_RACK_U 3 [get_cells panel]
    set_property RT_RACK_U 18 [get_cells cooling]
    foreach {group name count top} {computers unit 18 48 trays unit 9 30 powers shelf 8 16} {
        for {set i 0} {$i < $count} {incr i} {
            set_property RT_RACK_U [expr {$top-$i}] [get_cells [format {%s[%d]/%s} $group $i $name]]
        }
    }
}
current_block rt_greenfield_compute_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set r 0} {$r < $count} {incr r} {
        set rack [get_cells [format {racks[%d]/rack} $r]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$r*800}] 0 0] $rack
    }
}
current_block rt_greenfield_leaf_rack {
    set positions [llength [get_pins -regexp {^panel/front\[[0-9]+\]$}]]
    set height [expr {($positions+23)/24}]
    set_property RT_RACK_U [expr {49-$height}] [get_cells panel]
    set_property RT_RACK_U [expr {48-$height}] [get_cells leaf]
}
current_block rt_greenfield_leaf_plane {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set l 0} {$l < $count} {incr l} {
        set name [format {racks[%d]/rack} $l]
        set rack [get_cells $name]
        set_property RT_POSITION_MM [list [expr {$l*800}] 0 0] $rack
        # Every installed patch carries one active downlink. All installed uplinks count.
        set down {}
        for {set i 0} {[llength [get_cells [format {%s/patches[%d]/cable} $name $i]]]} {incr i} {
            lappend down {*}[get_pins [format {%s/leaf/p[%d]} $name $i]]
        }
        set up {}
        set positions [llength [get_pins -regexp [format {^racks\[%d\]/rack/up\[[0-9]+\]$} $l]]]
        for {set i 0} {$i < $positions} {incr i} {
            lappend up {*}[get_pins [format {%s/leaf/p[%d]} $name [expr {64+$i}]]]
        }
        set_property RT_BANDWIDTH_DOWNLINKS $down $rack
        set_property RT_BANDWIDTH_UPLINKS $up $rack
        set_property RT_MAX_OVERSUBSCRIPTION {1 1} $rack
    }
}
current_block rt_greenfield_leaf_row {
    set count 0
    while {[llength [get_cells [format {planes[0]/plane/racks[%d]/rack} $count]]]} {incr count}
    for {set p 0} {$p < 4} {incr p} {
        set plane [format {planes[%d]/plane} $p]
        set_property RT_POSITION_MM [list [expr {$p*$count*800}] 0 0] [get_cells $plane]
        for {set l 0} {$l < $count} {incr l} {
            set_property RT_ROW [current_block] [get_cells [format {%s/racks[%d]/rack} $plane $l]]
        }
    }
}
current_block rt_greenfield_spine_rack {
    set_property RT_RACK_U 48 [get_cells spine]
}
current_block rt_greenfield_spine_row {
    set count [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set s 0} {$s < $count} {incr s} {
        set rack [get_cells [format {racks[%d]/rack} $s]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$s*800}] 0 0] $rack
    }
}
current_block rt_greenfield_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set_property RT_POSITION_MM [list 0 0 [expr {$r*3200}]] [get_cells [format {rows[%d]/row} $r]]
    }
    set_property RT_POSITION_MM [list 0 0 [expr {$rows*3200}]] [get_cells leaf_row]
    for {set p 0} {$p < 4} {incr p} {
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+1+$p)*3200}]] [get_cells [format {planes[%d]/plane/spine_row} $p]]
    }
}

# Each public rail carries the two corresponding faces of every compute tray.
foreach p {0 1 2 3} {
    set pins [get_pins -regexp [format {^DC/HALL/rows\[[0-9]+\]/row/racks\[[0-9]+\]/rack/computers\[[0-9]+\]/unit/uplink\[(%d|%d)\]$} [expr {2*$p}] [expr {2*$p+1}]]]
    create_network_domain rail$p
    set_property RT_REACHABILITY_TERMINALS $pins [get_domains rail$p]
    set_property RT_PLANE_FROM_DOMAIN [get_domains rail$p] [create_plane rail$p]
}
set iso_c [create_contract independent_rails]
set_property RT_CONTRACT_PLANES [get_planes -glob {rail*}] $iso_c
set_property RT_CONTRACT_DISJOINT {switch cable} $iso_c
