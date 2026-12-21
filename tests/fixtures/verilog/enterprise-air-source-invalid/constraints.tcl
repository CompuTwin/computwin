# Exact authored rack positions; no device/connector world coordinates.
foreach {rack xyz} {HALL/MMR {-2400 0 -3000} HALL/HDA {-1200 0 -3000} HALL/EDA_ROW_1 {-600 0 0} HALL/EDA_ROW_2 {-600 0 4000} HALL/spine_row/rack {-1800 0 2000}} {
 set_property RT_POSITION_MM $xyz [get_cells $rack]
}
set_property RT_ROW [get_cells HALL/spine_row] [get_cells HALL/spine_row/rack]
set_property RT_RACK_U 42 [get_cells HALL/spine_row/rack/panel]
for {set i 0} {$i<2} {incr i} {set_property RT_RACK_U [expr {41-$i}] [get_cells [format {HALL/spine_row/rack/spines[%d]/spine} $i]]}
foreach {panel slot} {HALL/MMR/panel 41 HALL/HDA/mmr 41 HALL/HDA/row_1 40 HALL/HDA/row_2 39 HALL/EDA_ROW_1/panel 42 HALL/EDA_ROW_2/panel 42} {set_property RT_RACK_U $slot [get_cells $panel]}
for {set r 0} {$r<2} {incr r} {
 set row [format {HALL/rows[%d]/row} $r]
 for {set k 0} {$k<10} {incr k} {
  set rack [format {%s/racks[%d]/rack} $row $k]
  set_property RT_ROW [get_cells $row] [get_cells $rack]
  set_property RT_POSITION_MM [list [expr {$k*600}] 0 [expr {$r*4000}]] [get_cells $rack]
  set_property RT_RACK_U 42 [get_cells $rack/panel]
  set_property RT_RACK_U 41 [get_cells $rack/node]
 }
 set rack $row/leaf_rack
 set_property RT_ROW [get_cells $row] [get_cells $rack]
 set_property RT_POSITION_MM [list 6000 0 [expr {$r*4000}]] [get_cells $rack]
 set_property RT_RACK_U 42 [get_cells $rack/panel]
 for {set l 0} {$l<2} {incr l} {set_property RT_RACK_U [expr {41-$l}] [get_cells [format {%s/leaves[%d]/leaf} $rack $l]]}
}
