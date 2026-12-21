# Placement and reachability from the hand-authored structure original. Its
# nvl72_super_rack elevation counts from the top: tray t at U1+t is native U48-t
# and NVLink switch tray s at U9+s is U40-s. The structure's compute rack template
# authors pp1 without a slot, so the endpoint panel's rack unit stays unknown (the
# legacy expander's default rack-base coordinate is not an authored fact). Its
# slotless leaf and spine racks use the original's generated rack units: 2U panel
# at U47-48 above the leaf at U46; each spine at U48. Racks follow the original
# coordinates; compute_reachability_domains name NIC 0 and NIC 1.
# Authored per module (RT-ARCH-814 step 4b.3a): a `current_block <module>` body runs once per
# distinct term of that module and the build repeats its clauses over every placement. Paths and
# positions are relative to the block (a rack in its row, a row in the hall), and the blocks are
# listed from the rack up (any order works). The plane domains are the hall's, flat `DC/HALL:plane<P>`; the hall is the
# only one, so they cover the whole design. A domain is owned by the deepest scope that holds all
# its terminals, so a row of one rack or a hall of one row declares none of its own.

current_block rt_hs200_compute_rack {
    set panel_u {}
    for {set p 0} {[get_pins [format {computers[0]/unit/uplink[%d]} $p]] ne {}} {incr p} {set pins($p) {}}
    for {set t 0} {$t<8} {incr t} {
        set computer [format {computers[%d]/unit} $t]
        set_property RT_RACK_U [expr {48-$t}] [get_cells $computer]
        set_property RT_RACK_U [expr {40-$t}] [get_cells [format {trays[%d]/unit} $t]]
        foreach p [array names pins] {lappend pins($p) {*}[get_pins [format {%s/uplink[%d]} $computer $p]]}
    }
    if {$panel_u ne {}} {set_property RT_RACK_U $panel_u [get_cells panel]}
    # NIC p of the rack's computers: the rack's piece of plane p.
    foreach p [array names pins] {
        create_network_domain plane$p
        set_property RT_REACHABILITY_TERMINALS $pins($p) [get_domains plane$p]
    }
}

current_block rt_hs200_leaf_rack {
    set_property RT_RACK_U 46 [get_cells leaf]
    set_property RT_RACK_U 47 [get_cells panel]
}

current_block rt_hs200_spine_rack {
    set_property RT_RACK_U 48 [get_cells spine]
}

current_block rt_hs200_spine_row {
    set spines [llength [get_cells -regexp {^racks\[[0-9]+\]/unit$}]]
    for {set s 0} {$s<$spines} {incr s} {
        set rack [format {racks[%d]/unit} $s]
        set_property RT_ROW [current_block] [get_cells $rack]
        set_property RT_POSITION_MM [list [expr {$s*600}] 0 0] [get_cells $rack]
    }
}

current_block rt_hs200_row {
    set width [llength [get_cells -regexp {^racks\[[0-9]+\]/unit$}]]
    set planes [llength [get_cells -regexp {^leaf_planes\[[0-9]+\]/plane$}]]
    set leaf_racks 0
    while {[get_cells [format {leaf_planes[0]/plane/leaf_racks[%d]/unit} $leaf_racks]] ne {}} {incr leaf_racks}
    for {set p 0} {$p<$planes} {incr p} {set pieces($p) {}}
    for {set k 0} {$k<$width} {incr k} {
        set rack [format {racks[%d]/unit} $k]
        set_property RT_ROW [current_block] [get_cells $rack]
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] [get_cells $rack]
        foreach p [array names pieces] {lappend pieces($p) {*}[get_domains [format {%s:plane%d} $rack $p]]}
    }
    # The row's piece of each plane: its racks' pieces. A row of one rack holds the terminals of one
    # child scope, so it declares nothing and the rack's own domain stands for the row.
    if {$width > 1} {
        foreach p [array names pieces] {
            create_network_domain plane$p
            set_property RT_REACHABILITY_TERMINALS $pieces($p) [get_domains plane$p]
        }
    }
    for {set p 0} {$p<$planes} {incr p} {
        for {set l 0} {$l<$leaf_racks} {incr l} {
            set rack [format {leaf_planes[%d]/plane/leaf_racks[%d]/unit} $p $l]
            set_property RT_ROW [current_block] [get_cells $rack]
            set_property RT_POSITION_MM [list [expr {($width+$p*$leaf_racks+$l)*600}] 0 0] [get_cells $rack]
        }
    }
}

current_block rt_hs200_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    for {set p 0} {$p<$planes} {incr p} {set pieces($p) {}}
    for {set r 0} {$r<$rows} {incr r} {
        set row [format {rows[%d]/row} $r]
        # The row frame: its racks are positioned relative to it.
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells $row]
        for {set p 0} {$p<$planes} {incr p} {
            # A row of one rack declares no domain: the rack's stands for it.
            if {[get_cells [format {%s/racks[1]/unit} $row]] ne {}} {set piece [get_domains [format {%s:plane%d} $row $p]]} else {set piece [get_domains [format {%s/racks[0]/unit:plane%d} $row $p]]}
            lappend pieces($p) {*}$piece
        }
    }
    for {set p 0} {$p<$planes} {incr p} {
        # Plane p's spine row follows the compute rows.
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$p)*2400}]] [get_cells [format {planes[%d]/plane/spine_row} $p]]
    }
    # Plane p of the hall: the pieces of its rows, flat DC/HALL:plane<P>. A hall of one row holds the
    # terminals of one child scope, so it declares nothing and that row's domain stands for the hall.
    if {$rows > 1} {
        for {set p 0} {$p<$planes} {incr p} {
            create_network_domain plane$p
            set_property RT_REACHABILITY_TERMINALS $pieces($p) [get_domains plane$p]
        }
    }
}
