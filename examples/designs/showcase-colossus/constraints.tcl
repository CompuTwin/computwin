# Original Colossus placement (examples/showcase/colossus/colossus.intent.yaml):
# hall h sits at x = (h mod 5) x 60 m, z = floor(h/5) x 45 m (five hall
# columns). Inside a hall, row r is at z = r x 2400 mm with its compute racks
# along x at the 600 mm rack pitch; its leaf planes follow the full row width W
# (the most racks any row of the hall has), from x = W x 600 mm, plane p's
# leaves at (p x leaves + l) x 600 mm. Hall plane p places its spine
# row at z = (rows+p) x 2400 mm and its core row at
# z = (rows+planes+p) x 2400 mm. Top-down slots normalized to bottom-up rack
# units; device and connector XYZ stay unknown.
# The original declares no explicit domain. Its expansion gives NIC p of every
# computer its own leaf, spine and core plane with no link between planes, so
# one domain over every NIC is unreachable. Each plane is its own reachability
# domain: NIC p of every computer.
# Authored per module (RT-ARCH-814): a `current_block <module>` body runs once per distinct term of
# that module and the build repeats its clauses over every placement. Paths and positions are
# relative to the block (a rack in its row, a row in its hall, a hall in the datacenter), a block
# counts its own children instead of testing an index of anything above it (the last row of a hall
# of 16 or 15 racks is another term of the hall and the row), and the blocks are listed from the
# rack up (any order works). Plane p's domain is declared piecewise: a rack holds the pieces of
# its nodes' NIC p, a row collects its racks', a hall its rows', and the datacenter, the
# deepest scope holding NIC p of every computer, owns the domain `DC:plane<P>` over all halls. A
# block whose terminals lie in one child scope (a row of one rack, a hall of one row, a datacenter of
# one hall) declares no domain and its parent takes the piece from below.
# The hall states the place of the leaf planes: the full width W of its rows is the largest rack count
# among them (the last row of a hall has 16 or 15 racks, and a row cannot see the others), and leaf
# plane p of row r is framed in the hall at x = (W + p x leaves(r)) x 600 mm, z = r x 2400 mm, the row's
# own z. No dimension of the design is written as a number here.

current_block rt_scl_compute_rack {
    set nodes [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    set_property RT_RACK_U 40 [get_cells panel]
    for {set p 0} {[get_pins [format {nodes[0]/node/p[%d]} $p]] ne {}} {incr p} {set pins($p) {}}
    for {set n 0} {$n<$nodes} {incr n} {
        set node [format {nodes[%d]/node} $n]
        set_property RT_RACK_U [expr {40-2*($n+1)}] [get_cells $node]
        foreach p [array names pins] {lappend pins($p) {*}[get_pins [format {%s/p[%d]} $node $p]]}
    }
    # NIC p of the rack's computers: the rack's piece of plane p.
    foreach p [array names pins] {
        create_network_domain plane$p
        set_property RT_REACHABILITY_TERMINALS $pins($p) [get_domains plane$p]
    }
}

current_block rt_scl_leaf_rack {
    set_property RT_RACK_U 41 [get_cells panel]
    set_property RT_RACK_U 40 [get_cells leaf]
}

current_block rt_scl_spine_rack {
    set_property RT_RACK_U 42 [get_cells spine]
}

current_block rt_scl_core_rack {
    set_property RT_RACK_U 42 [get_cells core]
}

# A plane of leaf racks: leaf rack l at l x 600 mm within the plane.
current_block rt_scl_leaf_plane {
    set leaves [llength [get_cells -regexp {^leaf_racks\[[0-9]+\]/rack$}]]
    for {set l 0} {$l<$leaves} {incr l} {
        set_property RT_POSITION_MM [list [expr {$l*600}] 0 0] [get_cells [format {leaf_racks[%d]/rack} $l]]
    }
}

# Spine and core rows of a hall plane: rack s at s x 600 mm of its row.
current_block rt_scl_spine_row {
    set racks [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set s 0} {$s<$racks} {incr s} {
        set rack [format {racks[%d]/rack} $s]
        set_property RT_ROW [current_block] [get_cells $rack]
        set_property RT_POSITION_MM [list [expr {$s*600}] 0 0] [get_cells $rack]
    }
}

current_block rt_scl_core_row {
    set racks [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    for {set s 0} {$s<$racks} {incr s} {
        set rack [format {racks[%d]/rack} $s]
        set_property RT_ROW [current_block] [get_cells $rack]
        set_property RT_POSITION_MM [list [expr {$s*600}] 0 0] [get_cells $rack]
    }
}

current_block rt_scl_planar_row {
    set width [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    set leaves 0
    while {[get_cells [format {planes[0]/plane/leaf_racks[%d]/rack} $leaves]] ne {}} {incr leaves}
    for {set p 0} {$p<$planes} {incr p} {set pieces($p) {}}
    for {set k 0} {$k<$width} {incr k} {
        set rack [format {racks[%d]/rack} $k]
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
    # The hall frames each leaf plane (see rt_scl_multihall_hall); the row marks its leaf racks.
    for {set p 0} {$p<$planes} {incr p} {
        for {set l 0} {$l<$leaves} {incr l} {
            set_property RT_ROW [current_block] [get_cells [format {planes[%d]/plane/leaf_racks[%d]/rack} $p $l]]
        }
    }
}

current_block rt_scl_multihall_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    set planes [llength [get_cells -regexp {^planes\[[0-9]+\]/plane$}]]
    for {set p 0} {$p<$planes} {incr p} {set pieces($p) {}}
    # The full row width: the most racks of any row of the hall.
    set full_width 0
    for {set r 0} {$r<$rows} {incr r} {
        set width 0
        while {[get_cells [format {rows[%d]/row/racks[%d]/rack} $r $width]] ne {}} {incr width}
        if {$width > $full_width} {set full_width $width}
    }
    for {set r 0} {$r<$rows} {incr r} {
        set row [format {rows[%d]/row} $r]
        # Leaf plane p of the row follows the full width, after the leaves of the planes before it.
        set row_planes 0
        while {[get_cells [format {%s/planes[%d]/plane} $row $row_planes]] ne {}} {incr row_planes}
        set leaves 0
        while {[get_cells [format {%s/planes[0]/plane/leaf_racks[%d]/rack} $row $leaves]] ne {}} {incr leaves}
        for {set p 0} {$p<$row_planes} {incr p} {
            set_property RT_POSITION_MM [list [expr {($full_width+$p*$leaves)*600}] 0 [expr {$r*2400}]] [get_cells [format {%s/planes[%d]/plane} $row $p]]
        }
        # The row frame: its racks are positioned relative to it.
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells $row]
        foreach p [array names pieces] {
            # A row of one rack declares no domain: the rack's stands for it.
            if {[get_cells [format {%s/racks[1]/rack} $row]] ne {}} {set piece [get_domains [format {%s:plane%d} $row $p]]} else {set piece [get_domains [format {%s/racks[0]/rack:plane%d} $row $p]]}
            lappend pieces($p) {*}$piece
        }
    }
    for {set p 0} {$p<$planes} {incr p} {
        # Plane p's spine row follows the compute rows, its core row the spine rows.
        set plane [format {planes[%d]/plane} $p]
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$p)*2400}]] [get_cells $plane/spine_row]
        set_property RT_POSITION_MM [list 0 0 [expr {($rows+$planes+$p)*2400}]] [get_cells $plane/core_row]
    }
    # Plane p of the hall: the pieces of its rows. A hall of one row holds the terminals of one child
    # scope, so it declares nothing and that row's domain stands for the hall.
    if {$rows > 1} {
        foreach p [array names pieces] {
            create_network_domain plane$p
            set_property RT_REACHABILITY_TERMINALS $pieces($p) [get_domains plane$p]
        }
    }
}

current_block rt_scl_multihall_datacenter {
    set hall_columns 5
    set halls [llength [get_cells -regexp {^halls\[[0-9]+\]/hall$}]]
    set planes 0
    while {[get_cells [format {halls[0]/hall/planes[%d]/plane} $planes]] ne {}} {incr planes}
    for {set p 0} {$p<$planes} {incr p} {set pieces($p) {}}
    for {set h 0} {$h<$halls} {incr h} {
        set hall [format {halls[%d]/hall} $h]
        set_property RT_POSITION_MM [list [expr {($h%$hall_columns)*60000}] 0 [expr {($h/$hall_columns)*45000}]] [get_cells $hall]
        foreach p [array names pieces] {
            # A hall of one row declares no domain (that row's stands for it, or the rack's when the
            # row has one rack): the piece is the deepest declared one.
            if {[get_cells [format {%s/rows[1]/row} $hall]] ne {}} {
                set piece [get_domains [format {%s:plane%d} $hall $p]]
            } elseif {[get_cells [format {%s/rows[0]/row/racks[1]/rack} $hall]] ne {}} {
                set piece [get_domains [format {%s/rows[0]/row:plane%d} $hall $p]]
            } else {
                set piece [get_domains [format {%s/rows[0]/row/racks[0]/rack:plane%d} $hall $p]]
            }
            lappend pieces($p) {*}$piece
        }
    }
    # NIC p of every computer of every hall: the datacenter owns the plane domains. A datacenter of
    # one hall holds the terminals of one child scope and declares nothing.
    if {$halls > 1} {
        foreach p [array names pieces] {
            create_network_domain plane$p
            set_property RT_REACHABILITY_TERMINALS $pieces($p) [get_domains plane$p]
        }
    }
}
