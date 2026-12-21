# Integer millimetres and rack U are authored demo assumptions.
set rows [get_cells -regexp {^DC/hall/rows\[[0-9]+\]/row$}]
set r 0
foreach row $rows {
    set k 0
    foreach rack [get_cells -regexp [format {^DC/hall/rows\[%d\]/row/racks\[[0-9]+\]/p[12][12]/rack$} $r]] {
        set_property RT_ROW $row $rack
        set_property RT_POSITION_MM [list [expr {$k*800}] 0 [expr {$r*3000}]] $rack
        set u 1
        foreach computer [get_cells -regexp [format {^DC/hall/rows\[%d\]/row/racks\[%d\]/p[12][12]/rack/trays\[[0-9]+\]/tray/boards\[[0-9]+\]/computer$} $r $k]] {
            set_property RT_RACK_U $u $computer
            incr u 2
        }
        incr k
    }
    set l 0
    foreach rack [get_cells -regexp [format {^DC/hall/rows\[%d\]/row/leaves\[[0-9]+\]/rack$} $r]] {
        set_property RT_ROW $row $rack
        set_property RT_POSITION_MM [list [expr {(8+$l)*800}] 0 [expr {$r*3000}]] $rack
        set_property RT_RACK_U 1 [get_cells -regexp [format {^DC/hall/rows\[%d\]/row/leaves\[%d\]/rack/network_switch$} $r $l]]
        incr l
    }
    incr r
}
set s 0
foreach rack [get_cells -regexp {^DC/hall/network_row/spines\[[0-9]+\]/rack$}] {
    set_property RT_ROW [get_cells DC/hall/network_row] $rack
    set_property RT_POSITION_MM [list [expr {$s*800}] 0 [expr {$r*3000}]] $rack
    set_property RT_RACK_U 1 [get_cells -regexp [format {^DC/hall/network_row/spines\[%d\]/rack/network_switch$} $s]]
    incr s
}
