# Each 42U rack holds a 2U endpoint in U41–42 and a router in U40.
current_block rt_cm2_rack {
    set_property RT_RACK_U 41 [get_cells endpoint]
    set_property RT_RACK_U 40 [get_cells router]
}

# Each grid column is one logical node containing a rack. The rack uses its
# row as its physical reference, with two 600 mm rack pitches per node.
current_block rt_cm2_row {
    set columns [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    for {set k 0} {$k < $columns} {incr k} {
        set rack [get_cells [format {nodes[%d]/node/rack} $k]]
        set_property RT_POSITION_MM [list [expr {$k*1200}] 0 0] $rack
    }
}

current_block rt_cm2_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    for {set r 0} {$r < $rows} {incr r} {
        set row [get_cells [format {rows[%d]/row} $r]]
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] $row
    }
}
