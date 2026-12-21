# All placement is a configured demo envelope, never a vendor measurement.
current_block rt_riscv_demo_datacenter {
    set column 0
    foreach rack [get_cells -regexp {^racks\[[0-9]+\]/rack$}] {
        set_property RT_POSITION_MM [list [expr {$column*800}] 0 0] $rack
        incr column
    }
}

current_block rt_riscv_demo_rack {
    set_property RT_RACK_U 40 [get_cells network_switch]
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
