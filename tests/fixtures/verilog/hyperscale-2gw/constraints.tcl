# Explicit source placement, rack-unit budgets, plane reachability and the latency and hop bounds of
# the striped-row 2 GW, authored per module (RT-ARCH-814 steps 4b.3a, 4b.3c and 4b.3i). A
# `current_block <module>` body runs once per distinct term of that module and the build repeats its
# clauses over every placement. Paths are relative to the block, positions are relative to the block
# (rack in row, row in hall, hall in its floor's grid, floor in the datacenter), and the blocks are
# listed from the rack up (any order works: a domain of a scope below is checked after all bodies
# run). Racks are transparent containers: they hold trays and devices, declare no terminals and are
# never a node of the connection graph. A module in a tray has no RT_RACK_U of its own; the tray is
# placed. No power fact is authored.
#
# Plane P = 4p+o is one reachability domain over the whole site, composed from the row upward: the
# row's piece lists the one lane of plane P of every node of the row (node n of rack r is rear
# position q = 18 (r mod 2) + n, shuffle in face i = q mod 4, so its lane in plane 4p+o is lane
# y = (o-i) mod 4 of face p), each scope above lists its children's pieces, and the site's `DC:plane<P>`
# (the deepest scope that holds all the plane's terminals) is the only claim. The hall's, the
# floor's and the row's domains are pieces. A scope with one child declares nothing and the child's
# domain stands for it (a floor of one hall, a datacenter of one floor or hall). The spine halls hold
# no NIC and declare no piece.

# A node rack: computers (1U each) at U 1..18, then the nine NVLink switch trays.
current_block hs_compute_rack {
    for {set c 0} {$c<18} {incr c} {
        set_property RT_RACK_U [expr {$c+1}] [get_cells [format {computers[%d]/unit} $c]]
    }
    for {set s 0} {$s<9} {incr s} {
        set_property RT_RACK_U [expr {19+$s}] [get_cells [format {switches[%d]/unit} $s]]
    }
}

# Each leaf is exactly 1:1 and single plane: D down faces and D up faces (an odd count when RACKS / 2
# is odd; the row-end merge reconciles it).
current_block hs_group {
    set panels 0
    while {[get_cells [format {panels[%d]/tray} $panels]] ne {}} {incr panels}
    set faces [expr {9*$panels}]
    for {set o 0} {$o<4} {incr o} {
        set leaf [format {leaves[%d]/leaf} $o]
        set down {}
        for {set k 0} {$k<4*$faces} {incr k} {lappend down {*}[get_pins [format {%s/down[%d]} $leaf $k]]}
        set up {}
        for {set k 0} {$k<4*$faces} {incr k} {lappend up {*}[get_pins [format {%s/up[%d]} $leaf $k]]}
        set_property RT_BANDWIDTH_DOWNLINKS $down [get_cells $leaf]
        set_property RT_BANDWIDTH_UPLINKS $up [get_cells $leaf]
        set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells $leaf]
    }
}

# A leaf rack stands two groups one above the other; a group is its panels (2U each) and then its
# four leaves (2U each): group g from U 1+g*(2*PAIRS+8), 2 (2 PAIRS + 8) units in all.
current_block hs_leaf_rack {
    set pairs 0
    while {[get_cells [format {groups[0]/group/panels[%d]/tray} $pairs]] ne {}} {incr pairs}
    set height [expr {2*$pairs+8}]
    for {set g 0} {$g<2} {incr g} {
        set base [expr {1+$g*$height}]
        for {set j 0} {$j<$pairs} {incr j} {
            set_property RT_RACK_U [expr {$base+2*$j}] [get_cells [format {groups[%d]/group/panels[%d]/tray} $g $j]]
        }
        for {set o 0} {$o<4} {incr o} {
            set_property RT_RACK_U [expr {$base+2*$pairs+2*$o}] [get_cells [format {groups[%d]/group/leaves[%d]/leaf} $g $o]]
        }
    }
}

# The row-end rack: tray x at U 1+x (1U trays of 8 two-face parts).
current_block hs_eor_rack {
    for {set x 0} {[get_cells [format {trays[%d]/tray} $x]] ne {}} {incr x} {
        set_property RT_RACK_U [expr {1+$x}] [get_cells [format {trays[%d]/tray} $x]]
    }
}

# The spine rack: per spine a patch frame of ceil(F/24) units (F the enumerated frame size that
# holds the faces in use) and the 2U spine above it.
current_block hs_spine_rack {
    # The frame size: the smallest power of two (at least 2) with no face of that index.
    set size 1
    while {[get_cells [format {spines[0]/faces[%d]/patch} $size]] ne {}} {set size [expr {2*$size}]}
    if {$size < 2} {set size 2}
    set ru [expr {($size+23)/24}]
    for {set s 0} {[get_cells [format {spines[%d]/spine} $s]] ne {}} {incr s} {
        set_property RT_RACK_U [expr {1+(2+$ru)*$s}] [get_cells [format {spines[%d]/frame} $s]]
        set_property RT_RACK_U [expr {1+(2+$ru)*$s+$ru}] [get_cells [format {spines[%d]/spine} $s]]
    }
}

# A row: node racks at 0.6 m pitch, then the four leaf racks. The row's piece of plane P: one lane of
# every node of the row.
current_block hs_row {
    set racks 0
    while {[get_cells [format {node_racks[%d]/rack} $racks]] ne {}} {incr racks}
    for {set k 0} {$k<$racks} {incr k} {
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] [get_cells [format {node_racks[%d]/rack} $k]]
    }
    for {set g 0} {$g<4} {incr g} {
        set_property RT_POSITION_MM [list [expr {($racks+$g)*600}] 0 0] [get_cells [format {leaf_racks[%d]/rack} $g]]
    }
    for {set P 0} {$P<32} {incr P} {
        set p [expr {$P/4}]
        set o [expr {$P%4}]
        set pins {}
        for {set r 0} {$r<$racks} {incr r} {
            for {set n 0} {$n<18} {incr n} {
                set i [expr {(2*($r%2)+$n)%4}]
                set y [expr {($o-$i+4)%4}]
                lappend pins {*}[get_pins [format {node_racks[%d]/rack/computers[%d]/unit/nic[%d]} $r $n [expr {4*$p+$y}]]]
            }
        }
        create_network_domain plane$P
        set_property RT_REACHABILITY_TERMINALS $pins [get_domains plane$P]
    }
}

# A hall: rows 2.4 m apart; the row-end racks of a row pair stand after the leaf racks at the same
# pitch, half of them in each row of the pair (racks e of pair q: row 2q + e div (ER/2), after the
# 10 node and 4 leaf rack positions). The hall's piece of plane P is the pieces of its rows.
current_block hs_hall {
    set rows 0
    while {[get_cells [format {rows[%d]/row} $rows]] ne {}} {incr rows}
    set racks 0
    while {[get_cells [format {rows[0]/row/node_racks[%d]/rack} $racks]] ne {}} {incr racks}
    set er 0
    while {[get_cells [format {pairs[0]/racks[%d]/rack} $er]] ne {}} {incr er}
    for {set r 0} {$r<$rows} {incr r} {
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells [format {rows[%d]/row} $r]]
    }
    for {set q 0} {$q<$rows/2} {incr q} {
        for {set e 0} {$e<$er} {incr e} {
            set rack [format {pairs[%d]/racks[%d]/rack} $q $e]
            set_property RT_POSITION_MM [list [expr {($racks+4+$e%($er/2))*600}] 0 [expr {(2*$q+$e/($er/2))*2400}]] [get_cells $rack]
        }
    }
    for {set P 0} {$P<32} {incr P} {
        set pieces {}
        for {set r 0} {$r<$rows} {incr r} {lappend pieces {*}[get_domains [format {rows[%d]/row:plane%d} $r $P]]}
        create_network_domain plane$P
        set_property RT_REACHABILITY_TERMINALS $pieces [get_domains plane$P]
    }
}

# A spine hall: its racks in rows of at most 46, 0.6 m apart in a row and 2.4 m between rows (736
# racks are 16 rows of 46, 27.6 m by 38.4 m).
current_block hs_spine_hall {
    for {set x 0} {[get_cells [format {racks[%d]/rack} $x]] ne {}} {incr x} {
        set_property RT_POSITION_MM [list [expr {($x%46)*600}] 0 [expr {($x/46)*2400}]] [get_cells [format {racks[%d]/rack} $x]]
    }
}

# The building (RT-ARCH-814 decisions 29 to 31, 37 and 38): per floor, a 5 x 5 grid of slots 15,000 mm
# (x) by 26,000 mm (z), centred at (15000*(i-2), 26000*(j-2)) in the floor's frame (origin at the
# centre of the core, y up, north is -z). The 16 outer slots hold the compute halls, clockwise from
# the north-west corner: h = 0..4 is (i, j) = (h, 0), h = 5..7 is (4, h-4), h = 8..12 is (12-h, 4),
# h = 13..15 is (0, 16-h); the middle 3 x 3 slots are the core (45 m by 78 m). Every hall's rows run
# along +z, so a hall's row-end face (its +x side) looks east; a hall east of the centre line
# (i >= 3) is turned a half turn so that its row-end face looks west, toward the building's centre
# line. A hall is 9,600 by 19,200 mm in its own frame, and its frame is "turn, then move", so the
# offset is the point of the hall's origin after the turn: for i <= 2 the origin is the north-west
# corner of the hall centred in its slot (offset = centre - (4800, 9600)), for i >= 3 the south-east
# corner (offset = centre + (4800, 9600)). Integers only. A floor of fewer than 16 halls uses the
# first halls of the table (design.v refuses more than 16). The table is one choice of this design: a
# placement frame takes any angle (the test suite places the same hall term on a ring).
# (No procedure: the evaluator runs only block bodies, so each block states the table.)

current_block hs_floor {
    set n 0
    while {[get_cells [format {halls[%d]/hall} $n]] ne {}} {incr n}
    for {set h 0} {$h<$n} {incr h} {
        if {$h<5} {set i $h; set j 0} elseif {$h<8} {set i 4; set j [expr {$h-4}]} elseif {$h<13} {set i [expr {12-$h}]; set j 4} else {set i 0; set j [expr {16-$h}]}
        if {$i<=2} {set turn 0; set x [expr {15000*($i-2)-4800}]; set z [expr {26000*($j-2)-9600}]} else {set turn 180; set x [expr {15000*($i-2)+4800}]; set z [expr {26000*($j-2)+9600}]}
        set cell [get_cells [format {halls[%d]/hall} $h]]
        set_property RT_ROTATION_DEG $turn $cell
        set_property RT_POSITION_MM [list $x 0 $z] $cell
    }
    # The floor's piece of plane P: its halls' pieces. A floor of one hall declares nothing: the
    # hall's domain stands for it.
    if {$n > 1} {
        for {set P 0} {$P<32} {incr P} {
            set pieces {}
            for {set h 0} {$h<$n} {incr h} {lappend pieces {*}[get_domains [format {halls[%d]/hall:plane%d} $h $P]]}
            create_network_domain plane$P
            set_property RT_REACHABILITY_TERMINALS $pieces [get_domains plane$P]
        }
    }
}

# Floors are 5 m apart in y. SPINE_HALLS spine halls are stacked in the core on the centre floors:
# spine hall s on floor (FLOORS - SPINE_HALLS) div 2 + s, each centred on the core. Without floor
# scopes the halls sit on the one floor's grid directly. The site's plane P is the claim over the
# floors' (or the halls') pieces, and carries the per-plane bounds: two network hops between leaves
# (leaf, spine, leaf) is NIC, leaf, spine, leaf, NIC: four links and three forwarding devices of
# two internal hops each, 10 graph-edge hops, a lane link through panels and cables counting as one
# link. The latency bound is configured intent: 30 microseconds between the two furthest nodes of a
# plane; the path spread bound is zero (every minimum-hop path of a pair is as long as every other).
current_block hs_datacenter {
    set floors 0
    while {[get_cells [format {multi_floor/floors[%d]/level} $floors]] ne {}} {incr floors}
    set halls 0
    while {[get_cells [format {single_floor/halls[%d]/hall} $halls]] ne {}} {incr halls}
    set spine_halls 0
    while {[get_cells [format {spine_halls[%d]/hall} $spine_halls]] ne {}} {incr spine_halls}
    set total [expr {$floors > 0 ? $floors : 1}]
    for {set s 0} {$s<$spine_halls} {incr s} {
        set racks 0
        while {[get_cells [format {spine_halls[%d]/hall/racks[%d]/rack} $s $racks]] ne {}} {incr racks}
        set cols [expr {$racks < 46 ? $racks : 46}]
        set lines [expr {($racks+45)/46}]
        set_property RT_POSITION_MM [list [expr {-($cols*600/2)}] [expr {(($total-$spine_halls)/2+$s)*5000}] [expr {-($lines*2400/2)}]] [get_cells [format {spine_halls[%d]/hall} $s]]
    }
    set children [expr {$floors + $halls}]
    for {set f 0} {$f<$floors} {incr f} {
        set_property RT_POSITION_MM [list 0 [expr {$f*5000}] 0] [get_cells [format {multi_floor/floors[%d]/level} $f]]
    }
    for {set h 0} {$h<$halls} {incr h} {
        if {$h<5} {set i $h; set j 0} elseif {$h<8} {set i 4; set j [expr {$h-4}]} elseif {$h<13} {set i [expr {12-$h}]; set j 4} else {set i 0; set j [expr {16-$h}]}
        if {$i<=2} {set turn 0; set x [expr {15000*($i-2)-4800}]; set z [expr {26000*($j-2)-9600}]} else {set turn 180; set x [expr {15000*($i-2)+4800}]; set z [expr {26000*($j-2)+9600}]}
        set cell [get_cells [format {single_floor/halls[%d]/hall} $h]]
        set_property RT_ROTATION_DEG $turn $cell
        set_property RT_POSITION_MM [list $x 0 $z] $cell
    }
    for {set P 0} {$P<32} {incr P} {
        set pieces {}
        for {set f 0} {$f<$floors} {incr f} {
            set floor [format {multi_floor/floors[%d]/level} $f]
            if {[get_cells [format {%s/halls[1]/hall} $floor]] ne {}} {
                lappend pieces {*}[get_domains [format {%s:plane%d} $floor $P]]
            } else {
                lappend pieces {*}[get_domains [format {%s/halls[0]/hall:plane%d} $floor $P]]
            }
        }
        for {set h 0} {$h<$halls} {incr h} {lappend pieces {*}[get_domains [format {single_floor/halls[%d]/hall:plane%d} $h $P]]}
        # A datacenter of one hall or one floor has no claim of its own (the deepest scope that
        # holds all the terminals owns the domain), so the bounds are authored only above one child.
        if {$children > 1} {
            create_network_domain plane$P
            set_property RT_REACHABILITY_TERMINALS $pieces [get_domains plane$P]
            set site [get_domains plane$P]
            set_property RT_MAX_HOP_COUNT 10 $site
            set_property RT_MAX_LATENCY_PS 30000000 $site
            set_property RT_MAX_LATENCY_PATH_SPREAD_PS 0 $site
        }
    }
}
