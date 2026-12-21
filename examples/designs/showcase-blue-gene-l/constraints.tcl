# Original placement: rack k of row r at x=k*600 mm, z=r*2400 mm (0.6 m rack
# and 2.4 m row pitch, one hall). Every computer NIC belongs to one required
# reachability domain over the torus. Rows and racks are counted from each
# block's own children so the script follows the elaborated population.
# Blade U slots are not authored: each original 1U blade tray holds both its
# computer and router in one slot, which native per-device rack placement cannot
# express without overlap (README boundary).
# Authored per module (RT-ARCH-814 step 4b.3a): a `current_block <module>` body runs once per
# distinct term of that module and the build repeats its clauses over every placement. Paths and
# positions are relative to the block (a rack in its row, a row in the hall). The torus domain is
# declared piecewise: a rack states its 32 blade NICs, a row collects its racks' pieces, and the
# hall, whose torus wiring closes the domain, owns it as `DC/HALL:torus`. A row of one rack or a
# hall of one row declares none of its own: the child's domain stands for it.

current_block rt_bgl_rack {
    set pins {}
    for {set n 0} {$n<32} {incr n} {
        lappend pins {*}[get_pins [format {blades[%d]/blade/cpu/p} $n]]
    }
    # The rack's piece of the torus: the NIC of each of its blades.
    create_network_domain torus
    set_property RT_REACHABILITY_TERMINALS $pins [get_domains torus]
}

current_block rt_bgl_row {
    set width [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    set pieces {}
    for {set k 0} {$k<$width} {incr k} {
        set rack [format {racks[%d]/rack} $k]
        set_property RT_ROW [current_block] [get_cells $rack]
        set_property RT_POSITION_MM [list [expr {$k*600}] 0 0] [get_cells $rack]
        lappend pieces {*}[get_domains [format {%s:torus} $rack]]
    }
    # The row's piece: its racks' pieces. A row of one rack declares nothing.
    if {$width > 1} {
        create_network_domain torus
        set_property RT_REACHABILITY_TERMINALS $pieces [get_domains torus]
    }
}

current_block rt_bgl_hall {
    set rows [llength [get_cells -regexp {^rows\[[0-9]+\]/row$}]]
    set pieces {}
    for {set r 0} {$r<$rows} {incr r} {
        set row [format {rows[%d]/row} $r]
        # The row frame: its racks are positioned relative to it.
        set_property RT_POSITION_MM [list 0 0 [expr {$r*2400}]] [get_cells $row]
        if {[get_cells [format {%s/racks[1]/rack} $row]] ne {}} {set piece [get_domains [format {%s:torus} $row]]} else {set piece [get_domains [format {%s/racks[0]/rack:torus} $row]]}
        lappend pieces {*}$piece
    }
    # The hall owns the torus: the pieces of its rows, DC/HALL:torus. A hall of one row holds the
    # terminals of one child scope, so it declares nothing and that row's domain stands for it.
    if {$rows > 1} {
        create_network_domain torus
        set_property RT_REACHABILITY_TERMINALS $pieces [get_domains torus]
    }
}
