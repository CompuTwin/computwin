# Explicit structure elevations are top-down; RackU is bottom-based. No connector XYZ inferred.
for {set r 0} {$r<2} {incr r} {
 set row [format {DC/HALL/rows[%d]/row} $r]
 for {set k 0} {$k<4} {incr k} {
  set rack [format {%s/racks[%d]/rack} $row $k]
  set_property RT_POSITION_MM [list [expr {$k*600}] 0 [expr {$r*2400}]] [get_cells $rack]
  set_property RT_ROW [get_cells $row] [get_cells $rack]
  for {set n 0} {$n<2} {incr n} {
   set_property RT_RACK_U [expr {41-2*$n}] [get_cells [format {%s/nodes[%d]/node} $rack $n]]
  }
  set_property RT_RACK_U 38 [get_cells $rack/pp1]
  set rack [format {%s/leaf_racks[%d]/rack} $row $k]
  set_property RT_POSITION_MM [list [expr {($k+4)*600}] 0 [expr {$r*2400}]] [get_cells $rack]
  set_property RT_ROW [get_cells $row] [get_cells $rack]
  set_property RT_RACK_U 42 [get_cells $rack/leaf]
  set_property RT_RACK_U 41 [get_cells $rack/pp1]
 }
}
foreach {row count z kind} {DC/HALL/spine_row 8 4800 spine DC/HALL/with_core/core_row 4 7200 core} {
 for {set k 0} {$k<$count} {incr k} {
  set rack [format {%s/racks[%d]/rack} $row $k]
  set_property RT_POSITION_MM [list [expr {$k*600}] 0 $z] [get_cells $rack]
  set_property RT_ROW [get_cells $row] [get_cells $rack]
  set_property RT_RACK_U 42 [get_cells $rack/$kind]
 }
}
