# Integer millimetres and rack U are authored demo assumptions.
current_block rt_riscv_hall {
    set row_count 0
    foreach row [get_cells -regexp {^rows\[[0-9]+\]/row$}] {
        set_property RT_POSITION_MM [list 0 0 [expr {$row_count*3000}]] $row
        incr row_count
    }
    set_property RT_POSITION_MM [list 0 0 [expr {$row_count*3000}]] [get_cells network_row]
}

current_block rt_riscv_hall_compute_row {
    set column 0
    foreach rack [get_cells -regexp {^racks\[[0-9]+\]/p[12][12]/rack$}] {
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$column*800}] 0 0] $rack
        incr column
    }
    foreach rack [get_cells -regexp {^leaves\[[0-9]+\]/rack$}] {
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$column*800}] 0 0] $rack
        incr column
    }
}

current_block rt_riscv_hall_network_row {
    set column 0
    foreach rack [get_cells -regexp {^spines\[[0-9]+\]/rack$}] {
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$column*800}] 0 0] $rack
        incr column
    }
}

foreach layout {11 12 21 22} {
    current_block rt_riscv_hall_compute_rack_$layout {
        set u 1
        set trays [llength [get_cells -regexp {^trays\[[0-9]+\]/tray$}]]
        for {set t 0} {$t < $trays} {incr t} {
            for {set b 0} {1} {incr b} {
                set computer [get_cells [format {trays[%d]/tray/boards[%d]/computer} $t $b]]
                if {![llength $computer]} {break}
                set_property RT_RACK_U $u $computer
                incr u 2
            }
        }
    }
}
current_block rt_riscv_hall_leaf_rack {
    set_property RT_RACK_U 1 [get_cells network_switch]
}
current_block rt_riscv_hall_spine_rack {
    set_property RT_RACK_U 1 [get_cells network_switch]
}
