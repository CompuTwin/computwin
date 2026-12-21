# Exact source rack origins and top-down elevation converted to bottom-up U.
for {set p 0} {$p<8} {incr p} {set pins($p) {}}
for {set r 0} {$r<4} {incr r} {
 set row [format {DC/HALL/rows[%d]/row} $r]
 for {set j 0} {$j<8} {incr j} {
  set rack [format {%s/racks[%d]/unit} $row $j]
  set_property RT_ROW [get_cells $row] [get_cells $rack]
  set_property RT_POSITION_MM [list [expr {$j*600}] 0 [expr {$r*2400}]] [get_cells $rack]
  set_property RT_RACK_U 40 [get_cells $rack/patch/pp1]
  for {set n 0} {$n<8} {incr n} {
   set computer [format {%s/nodes[%d]/unit} $rack $n]
   set_property RT_RACK_U [expr {38-$n*2}] [get_cells $computer]
   for {set p 0} {$p<8} {incr p} {lappend pins($p) {*}[get_pins [format {%s/p[%d]} $computer $p]]}
  }
 }
 set rack [format {%s/leaf_racks[0]/unit} $row]
 set_property RT_ROW [get_cells $row] [get_cells $rack]
 set_property RT_POSITION_MM [list 4800 0 [expr {$r*2400}]] [get_cells $rack]
 for {set l 0} {$l<8} {incr l} {
  set_property RT_RACK_U [expr {42-$l}] [get_cells [format {%s/leaves[%d]/unit} $rack $l]]
 }
}
for {set p 0} {$p<8} {incr p} {
 set row [format {DC/HALL/planes[%d]/plane/spine_row} $p]
 set rack $row/rack
 set_property RT_ROW [get_cells $row] [get_cells $rack]
 set_property RT_POSITION_MM [list 0 0 [expr {($p+4)*2400}]] [get_cells $rack]
 for {set s 0} {$s<2} {incr s} {set_property RT_RACK_U [expr {42-$s}] [get_cells [format {%s/spines[%d]/unit} $rack $s]]}
 create_network_domain plane$p
 set_property RT_REACHABILITY_TERMINALS $pins($p) [get_domains plane$p]
}
# Original physical_isolation:none: rails may share leaf/spine racks.
