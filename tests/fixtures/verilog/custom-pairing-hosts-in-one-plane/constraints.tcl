set custom 1
set racks 2
set planes 2
# Authored rack origins and named 42U compute elevation. No device XYZ is inferred.
set row {DC/HALL/rows[0]/row}
for {set r 0} {$r<$racks} {incr r} {
    set rack [format {%s/racks[%d]/rack} $row $r]
    set_property RT_POSITION_MM [list [expr {$r*600}] 0 0] [get_cells $rack]
    set_property RT_ROW [get_cells $row] [get_cells $rack]
    set_property RT_RACK_U 1 [get_cells $rack/pp1]
    for {set c 0} {$c<4} {incr c} {
        set node [format {%s/nodes[%d]/node} $rack $c]
        set_property RT_RACK_U [expr {42-$c}] [get_cells $node]
        if {$custom} {
            set p [expr {$c%2}]
            for {set n 0} {$n<2} {incr n} {
                lappend members($p) {*}[get_pins [format {%s/p[%d]} $node $n]]
            }
        }
    }
}
for {set p 0} {$p<$planes} {incr p} {
    for {set l 0} {$l<2} {incr l} {
        if {$custom} {set rack [format {%s/planes[%d]/plane/leaf_racks[%d]/rack} $row $p $l]} else {
            set rack [format {%s/leaf_racks[%d]/rack} $row $l]
        }
        set_property RT_POSITION_MM [list [expr {($racks+$p*2+$l)*600}] 0 0] [get_cells $rack]
        set_property RT_ROW [get_cells $row] [get_cells $rack]
        set_property RT_RACK_U 42 [get_cells $rack/pp1]
        set_property RT_RACK_U 41 [get_cells $rack/leaf]
        lappend leaves($p) {*}[get_cells $rack/leaf]
    }
    if {$custom} {set sr [format {DC/HALL/planes[%d]/plane/spine_row} $p]} else {set sr DC/HALL/spine_row}
    set rack [format {%s/racks[0]/rack} $sr]
    set_property RT_POSITION_MM [list 0 0 [expr {($p+1)*2400}]] [get_cells $rack]
    set_property RT_ROW [get_cells $sr] [get_cells $rack]
    set_property RT_RACK_U 42 [get_cells $rack/spine]
    if {$custom} {
        create_network_domain plane$p
        set_property RT_REACHABILITY_TERMINALS $members($p) [get_domains plane$p]
        set_property RT_PLANE_FROM_DOMAIN [get_domains plane$p] [create_plane plane$p]
    }
}
if {$custom} {set iso_c [create_contract independent_planes]; set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $iso_c; set_property RT_CONTRACT_DISJOINT {switch cable} $iso_c; set_property RT_CONTRACT_MIN_PLANES 1 $iso_c}
