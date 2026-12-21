# Source rack(row=..., position=...) calls: two rows of 8 compute racks.
# Slot order is the generate index; the sources author no coordinates or rack heights.
for {set r 0} {$r<2} {incr r} {
    set row [format {SITE/rows[%d]/row} $r]
    for {set k 0} {$k<8} {incr k} {
        set_property RT_ROW [get_cells $row] [get_cells [format {%s/racks[%d]/rack/pod/u} $row $k]]
    }
}
