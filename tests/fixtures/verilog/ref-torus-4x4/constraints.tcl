# Exact sparse reference layout: node width = (one compute + one switch rack + gap) * 600 mm.
# Source: torus_sparse_node_width / torus_sparse_node_children in intent_resolution/torus.rs.
for {set y 0} {$y<4} {incr y} {
 set row [format {DC/HALL/rows[%d]/row} $y]
 for {set x 0} {$x<4} {incr x} {
  set node [format {%s/nodes[%d]} $row $x]
  set_property RT_POSITION_MM [list [expr {$x*1800}] 0 [expr {$y*2400}]] [get_cells $node/RACK_0]
  set_property RT_POSITION_MM [list [expr {$x*1800+600}] 0 [expr {$y*2400}]] [get_cells $node/SWITCH_RACK_0]
  set_property RT_ROW [get_cells $row] [get_cells $node/RACK_0]
  set_property RT_ROW [get_cells $row] [get_cells $node/SWITCH_RACK_0]
 }
}
