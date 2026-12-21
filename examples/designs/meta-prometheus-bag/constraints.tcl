# West and east are study coordinates. The regional cable includes route allowance.
current_block meta_pair {
    set_property RT_POSITION_MM {0 0 0} [get_cells west]
    set_property RT_POSITION_MM {18000000 0 0} [get_cells east]
}
current_block meta_building {
    # Switch locations are schematic. Keep rack and chassis packing open.
    set z -1500
    foreach leaf [get_cells -regexp {^leaves\[[0-3]\]/(dual|native)/sw$}] {
        set_property RT_POSITION_MM [list 0 0 $z] $leaf
        incr z 1000
    }
    for {set i 0} {$i < 2} {incr i} {
        set_property RT_POSITION_MM [list -1000 0 [expr {1000*$i-500}]] [get_cells [format {spines[%d]/sw} $i]]
    }
    for {set i 0} {$i < 4} {incr i} {
        set_property RT_POSITION_MM [list -2000 0 [expr {1000*$i-1500}]] [get_cells [format {aggregation[%d]/sw} $i]]
    }
    set racks [get_cells -regexp {^(catalina/(first|second)|clemente/single)$}]
    set x 1000
    foreach rack $racks {
        set_property RT_POSITION_MM [list $x 0 0] $rack
        incr x 1000
    }
}
# Configured planning allocation for compute only.
set compute [get_cells -regexp {^study/(west/catalina/(first|second)|east/clemente/single)$}]
set_property RT_POWER_MEMBERS $compute [get_cells study]
set_property RT_MAX_POWER_MILLIWATTS 255000000 [get_cells study]
set members [get_pins -regexp {^study/.+/modules\[[0-9]+\]/node/p\[[01]\]$}]
set_property RT_REACHABILITY_TERMINALS $members [create_network_domain backend]
set_property RT_MAX_HOP_COUNT 19 [get_domains backend]
