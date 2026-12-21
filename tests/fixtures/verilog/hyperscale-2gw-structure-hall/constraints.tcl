# Explicit source placement and plane reachability, authored per module (RT-ARCH-814 steps 4b.3a
# and 4b.3c). A `current_block <module>` body runs once per distinct term of that module and the
# build repeats its clauses over every placement. Paths are relative to the block, positions are
# relative to the block (rack in row, row in hall, shuffle rack in hall, hall in its floor's grid,
# floor in the datacenter), and the blocks are listed from the rack up (any order works: a domain of
# a scope below is checked after all bodies run). No power fact is authored.
#
# Plane p is one 2-tier leaf-spine fabric across the whole site. Its domain is composed from the
# rack upward: each scope lists its children's pieces, never every pin, and the site's `DC:plane<P>`
# (the deepest scope that holds all the plane's terminals) is the only claim. The hall's, the
# floor's and the row's domains are pieces. A scope with one child declares nothing and the child's
# domain stands for it (a row of one rack, a floor of one hall, a datacenter of one floor or hall).
# The spine halls hold no NIC and declare no piece.

current_block hs_compute_rack {
    foreach p {0 1 2 3} {set members($p) {}}
    for {set c 0} {$c<18} {incr c} {
        set computer [format {computers[%d]/unit} $c]
        set_property RT_RACK_U [expr {$c+1}] [get_cells $computer]
        foreach p {0 1 2 3} {lappend members($p) {*}[get_pins [format {%s/ethernet[%d]} $computer $p]]}
    }
    for {set s 0} {$s<9} {incr s} {set_property RT_RACK_U [expr {19+$s}] [get_cells [format {switches[%d]/unit} $s]]}
    set_property RT_RACK_U 28 [get_cells panel]
    # NIC p of every computer in the rack: a piece of the hall's plane p.
    foreach p {0 1 2 3} {
        create_network_domain plane$p
        set_property RT_REACHABILITY_TERMINALS $members($p) [get_domains plane$p]
    }
}

current_block hs_row {
    set racks [llength [get_cells -regexp {^computes\[[0-9]+\]/unit$}]]
    set groups [llength [get_cells -regexp {^leaves\[[0-9]+\]/unit$}]]
    set owners [expr {2*$groups}]
    foreach p {0 1 2 3} {set pieces($p) {}}
    for {set k 0} {$k<$racks} {incr k} {
        set rack [format {computes[%d]/unit} $k]
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] [get_cells $rack]
        foreach p {0 1 2 3} {lappend pieces($p) {*}[get_domains [format {%s:plane%d} $rack $p]]}
    }
    for {set g 0} {$g<$groups} {incr g} {
        set rack [format {leaves[%d]/unit} $g]
        set positions [expr {4*(($racks*18+$owners-1-$g*2)/$owners+($racks*18+$owners-2-$g*2)/$owners)}]
        set height [expr {($positions+23)/24}]
        set_property RT_POSITION_MM [list [expr {($racks+$g)*600}] 0 0] [get_cells $rack]
        set_property RT_RACK_U 1 [get_cells $rack/panel]
        for {set s 0} {$s<8} {incr s} {set_property RT_RACK_U [expr {1+$height+$s}] [get_cells [format {%s/switches[%d]/unit} $rack $s]]}
    }
    # The row's piece of each plane: its racks' pieces. A row of one rack holds the terminals of one
    # child scope, so it declares nothing and the rack's own domain stands for the row.
    if {$racks > 1} {
        foreach p {0 1 2 3} {
            create_network_domain plane$p
            set_property RT_REACHABILITY_TERMINALS $pieces($p) [get_domains plane$p]
        }
    }
}

current_block hs_hall {
    set rows 0
    while {[get_cells [format {rows[%d]/row} $rows]] ne {}} {incr rows}
    set racks 0
    while {[get_cells [format {rows[0]/row/computes[%d]/unit} $racks]] ne {}} {incr racks}
    set groups 0
    while {[get_cells [format {rows[0]/row/leaves[%d]/unit} $groups]] ne {}} {incr groups}
    for {set r 0} {$r<$rows} {incr r} {
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells [format {rows[%d]/row} $r]]
    }
    # The shuffle racks stand at the end of the row pair, after the leaf racks at the same pitch:
    # the rack of even uplink indexes (k = 0) in the first row of the pair, the rack of odd uplink
    # indexes (k = 1) in the second, one position per plane.
    for {set q 0} {$q<$rows/2} {incr q} {
        foreach p {0 1 2 3} {
            foreach k {0 1} {
                set rack [format {pairs[%d]/planes[%d]/racks[%d]/rack} $q $p $k]
                set_property RT_POSITION_MM [list [expr {($racks+$groups+$p)*600}] 0 [expr {(2*$q+$k)*2400}]] [get_cells $rack]
            }
        }
    }
    # The hall's piece of plane p: the pieces of its rows, or of the one rack of a row that has no
    # domain of its own. It is included by the floor or the datacenter, so it is a piece there.
    foreach p {0 1 2 3} {
        set pieces {}
        for {set r 0} {$r<$rows} {incr r} {
            if {$racks > 1} {set row [get_domains [format {rows[%d]/row:plane%d} $r $p]]} else {set row [get_domains [format {rows[%d]/row/computes[0]/unit:plane%d} $r $p]]}
            lappend pieces {*}$row
        }
        create_network_domain plane$p
        set_property RT_REACHABILITY_TERMINALS $pieces [get_domains plane$p]
    }
}

# The trays of a shuffle rack and of a fan-out frame stand one per rack unit from U1, tray t at
# RT_RACK_U 1+t (RT-ARCH-814 step 4b.3g). A tray holds its modules side by side and has no height
# of its own beyond its SKU's rack_units; a module has no RT_RACK_U. The cap on the count is the
# rack's height, guarded by name in design.v.
current_block hs_shuffle_rack {
    for {set t 0} {[get_cells [format {trays[%d]/tray} $t]] ne {}} {incr t} {
        set_property RT_RACK_U [expr {1+$t}] [get_cells [format {trays[%d]/tray} $t]]
    }
}

current_block hs_spine_fanout {
    for {set t 0} {[get_cells [format {trays[%d]/tray} $t]] ne {}} {incr t} {
        set_property RT_RACK_U [expr {1+$t}] [get_cells [format {trays[%d]/tray} $t]]
    }
}

# A spine block (the spines of one plane in one spine hall): the spine racks side by side in a
# row, centred on the block. The fan-out frames are scopes: their extent is unknown, so they carry
# no position.
current_block hs_spine_block {
    set count 0
    while {[get_cells [format {racks[%d]/unit} $count]] ne {}} {incr count}
    for {set t 0} {$t<$count} {incr t} {
        set_property RT_POSITION_MM [list [expr {(2*$t-($count-1))*300}] 0 0] [get_cells [format {racks[%d]/unit} $t]]
    }
}

# A spine hall: one row of spine racks per plane, 2,400 mm apart and centred on the hall.
current_block hs_spine_hall {
    foreach p {0 1 2 3} {
        set_property RT_POSITION_MM [list 0 0 [expr {(2*$p-3)*1200}]] [get_cells [format {planes[%d]/plane} $p]]
    }
}

# The building (RT-ARCH-814 decisions 29 to 31): per floor, a 5 x 5 grid of slots 20,000 mm (x) by
# 45,000 mm (z), centred at (20000*(i-2), 45000*(j-2)) in the floor's frame (origin at the centre of
# the core, y up, north is -z). The 16 outer slots hold the compute halls, clockwise from the
# north-west corner: h = 0..4 is (i, j) = (h, 0), h = 5..7 is (4, h-4), h = 8..12 is (12-h, 4),
# h = 13..15 is (0, 16-h); the middle 3 x 3 slots are the spine core. Every hall's rows run along
# +z, so a hall's shuffle face (its +x side) looks east; a hall east of the centre line (i >= 3) is
# turned a half turn so that its shuffle face looks west, toward the building's centre line. A hall
# is 15,000 by 38,400 mm in its own frame, and its frame is "turn, then move", so the offset is the
# point of the hall's origin after the turn: for i <= 2 the origin is the north-west corner of the
# hall centred in its slot (offset = centre - (7500, 19200)), for i >= 3 the south-east corner
# (offset = centre + (7500, 19200)). Integers only. A floor of fewer than 16 halls uses the first
# halls of the table (design.v refuses more than 16). The table is one choice of this design: a
# placement frame takes any angle (the test suite places the same hall term on a ring).
# (No procedure: the evaluator runs only block bodies, so each block states the table.)

current_block hs_floor {
    set n 0
    while {[get_cells [format {halls[%d]/hall} $n]] ne {}} {incr n}
    for {set h 0} {$h<$n} {incr h} {
        if {$h<5} {set i $h; set j 0} elseif {$h<8} {set i 4; set j [expr {$h-4}]} elseif {$h<13} {set i [expr {12-$h}]; set j 4} else {set i 0; set j [expr {16-$h}]}
        if {$i<=2} {set turn 0; set x [expr {20000*($i-2)-7500}]; set z [expr {45000*($j-2)-19200}]} else {set turn 180; set x [expr {20000*($i-2)+7500}]; set z [expr {45000*($j-2)+19200}]}
        set cell [get_cells [format {halls[%d]/hall} $h]]
        set_property RT_ROTATION_DEG $turn $cell
        set_property RT_POSITION_MM [list $x 0 $z] $cell
    }
    # The floor's piece of plane p: its halls' pieces. A floor of one hall declares nothing: the hall's
    # domain stands for it.
    if {$n > 1} {
        foreach p {0 1 2 3} {
            set pieces {}
            for {set h 0} {$h<$n} {incr h} {lappend pieces {*}[get_domains [format {halls[%d]/hall:plane%d} $h $p]]}
            create_network_domain plane$p
            set_property RT_REACHABILITY_TERMINALS $pieces [get_domains plane$p]
        }
    }
}

# Floors are 5 m apart in y and the N spine halls are stacked at the centre, one on each floor.
# Without floor scopes the halls sit on the one floor's grid directly. The site's plane p is the claim
# over the floors' (or the halls') pieces.
current_block hs_datacenter {
    for {set s 0} {[get_cells [format {spine_halls[%d]/hall} $s]] ne {}} {incr s} {
        set_property RT_POSITION_MM [list 0 [expr {$s*5000}] 0] [get_cells [format {spine_halls[%d]/hall} $s]]
    }
    set floors 0
    while {[get_cells [format {multi_floor/floors[%d]/level} $floors]] ne {}} {incr floors}
    set halls 0
    while {[get_cells [format {single_floor/halls[%d]/hall} $halls]] ne {}} {incr halls}
    set children [expr {$floors + $halls}]
    for {set f 0} {$f<$floors} {incr f} {
        set_property RT_POSITION_MM [list 0 [expr {$f*5000}] 0] [get_cells [format {multi_floor/floors[%d]/level} $f]]
    }
    for {set h 0} {$h<$halls} {incr h} {
        if {$h<5} {set i $h; set j 0} elseif {$h<8} {set i 4; set j [expr {$h-4}]} elseif {$h<13} {set i [expr {12-$h}]; set j 4} else {set i 0; set j [expr {16-$h}]}
        if {$i<=2} {set turn 0; set x [expr {20000*($i-2)-7500}]; set z [expr {45000*($j-2)-19200}]} else {set turn 180; set x [expr {20000*($i-2)+7500}]; set z [expr {45000*($j-2)+19200}]}
        set cell [get_cells [format {single_floor/halls[%d]/hall} $h]]
        set_property RT_ROTATION_DEG $turn $cell
        set_property RT_POSITION_MM [list $x 0 $z] $cell
    }
    if {$children > 1} {
        foreach p {0 1 2 3} {
            set pieces {}
            for {set f 0} {$f<$floors} {incr f} {
                set floor [format {multi_floor/floors[%d]/level} $f]
                if {[get_cells [format {%s/halls[1]/hall} $floor]] ne {}} {
                    lappend pieces {*}[get_domains [format {%s:plane%d} $floor $p]]
                } else {
                    lappend pieces {*}[get_domains [format {%s/halls[0]/hall:plane%d} $floor $p]]
                }
            }
            for {set h 0} {$h<$halls} {incr h} {lappend pieces {*}[get_domains [format {single_floor/halls[%d]/hall:plane%d} $h $p]]}
            create_network_domain plane$p
            set_property RT_REACHABILITY_TERMINALS $pieces [get_domains plane$p]
        }
    }
}
