# Original top-down device elevations and 600 mm rack pitch.
current_block rt_ft_computer_rack {
    for {set n 0} {$n < 2} {incr n} {
        set_property RT_RACK_U [expr {41-2*$n}] [get_cells [format {nodes[%d]/node} $n]]
    }
}
current_block rt_ft_leaf_rack  {set_property RT_RACK_U 42 [get_cells leaf]}
current_block rt_ft_spine_rack {set_property RT_RACK_U 42 [get_cells spine]}
current_block rt_ft_core_rack  {set_property RT_RACK_U 42 [get_cells core]}

current_block rt_ft_row {
    foreach {bank first} {racks 0 leaf_racks 4} {
        for {set k 0} {$k < 4} {incr k} {
            set rack [get_cells [format {%s[%d]/rack} $bank $k]]
            set_property RT_ROW [current_block] $rack
            set_property RT_POSITION_MM [list [expr {($first+$k)*600}] 0 0] $rack
        }
    }
}
foreach module {rt_ft_spine_row rt_ft_core_row} {
    current_block $module {
        set width [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
        for {set k 0} {$k < $width} {incr k} {
            set rack [get_cells [format {racks[%d]/rack} $k]]
            set_property RT_ROW [current_block] $rack
            set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] $rack
        }
    }
}
current_block rt_ft_hall {
    for {set r 0} {$r < 2} {incr r} {
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells [format {rows[%d]/row} $r]]
    }
    set_property RT_POSITION_MM {0 0 4800} [get_cells spine_row]
    set_property RT_POSITION_MM {0 0 7200} [get_cells {with_core/core_row}]
}
