# Source-authored rack origins and top-down U placements; no invented device XYZ.
# Host racks stand in a line, the leaf racks behind them, the spine racks across the aisle.
for {set i 0} {$i < 8} {incr i} {
    set rack [format {DC/HALL/ROW_0/host_racks[%d]/RACK} $i]
    set_property RT_POSITION_MM [list [expr {600 * $i}] 0 0] [get_cells $rack]
    set_property RT_RACK_U 42 [get_cells $rack/node0]
}
for {set i 0} {$i < 4} {incr i} {
    set rack [format {DC/HALL/ROW_0/leaf_racks[%d]/RACK} $i]
    set_property RT_POSITION_MM [list [expr {1200 * $i}] 1200 0] [get_cells $rack]
    set_property RT_RACK_U 41 [get_cells $rack/leaf]
}
for {set i 0} {$i < 2} {incr i} {
    set rack [format {DC/HALL/SPINE_ROW/spine_racks[%d]/RACK} $i]
    set_property RT_POSITION_MM [list [expr {1200 * $i}] 0 2400] [get_cells $rack]
    set_property RT_RACK_U 41 [get_cells $rack/spine]
}
