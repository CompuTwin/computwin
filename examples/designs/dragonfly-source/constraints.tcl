# Both source variants share rack coordinates and device elevations.
current_block rt_source_df_computer_rack {
    for {set n 0} {$n < 8} {incr n} {
        set_property RT_RACK_U [expr {41-2*$n}] [get_cells [format {nodes[%d]/node} $n]]
    }
}
current_block rt_source_df_router_rack {
    set_property RT_RACK_U 42 [get_cells group]
}
# A group can be logical or physical. The hall owns the cross-group spacing.
current_block rt_source_df_hall {
    for {set g 0} {$g < 4} {incr g} {
        set group [format {groups[%d]/group} $g]
        set count 0
        while {[llength [get_cells [format {%s/racks[%d]/rack} $group $count]]]} {
            incr count
        }
        set x [expr {($g%$count)*($count+5)*600}]
        set z [expr {($g/$count)*2400}]
        foreach {bank width first} [list racks $count 0 routers 4 $count] {
            for {set r 0} {$r < $width} {incr r} {
                set rack [get_cells [format {%s/%s[%d]/rack} $group $bank $r]]
                set_property RT_POSITION_MM [list [expr {$x+($first+$r)*600}] 0 $z] $rack
            }
        }
    }
}
