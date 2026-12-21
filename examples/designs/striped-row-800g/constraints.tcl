# Placement and reachability of the striped row, authored per module (RT-ARCH-814 step 4b.3i-vocab).
# A `current_block <module>` body runs once per distinct term of that module and its paths are
# relative to the module. Racks are transparent containers: they hold trays and devices, declare no
# terminals, and are never a node of the connection graph. A module in a tray has no RT_RACK_U of
# its own; the tray is placed.
#
# Plane P = 4p+o is one reachability domain over the whole site. It is composed upward: the row's
# piece lists the one lane of plane P of every node of the row (node n of rack r is rear position
# q = NODES*(r mod 2)+n, shuffle in face i = q mod 4, so its lane in plane 4p+o is y = (o-i) mod 4 of
# face p), and the site's domain lists the rows' pieces.

# A node rack: node n stands at U 1+2n (a node is 2U).
current_block sr_node_rack {
    for {set n 0} {[get_cells [format {nodes[%d]/node} $n]] ne {}} {incr n} {
        set_property RT_RACK_U [expr {1+2*$n}] [get_cells [format {nodes[%d]/node} $n]]
    }
}

# Each leaf is exactly 1:1 and single plane: D down faces and D up faces (an odd count when D is
# odd; the row-end merge reconciles it).
current_block sr_group {
    set panels 0
    while {[get_cells [format {panels[%d]/tray} $panels]] ne {}} {incr panels}
    set mods 0
    while {[get_cells [format {panels[0]/tray/slots[%d]/part} $mods]] ne {}} {incr mods}
    set d [expr {$panels*$mods}]
    set u $d
    for {set o 0} {$o<4} {incr o} {
        set leaf [format {leaves[%d]/leaf} $o]
        set down {}
        for {set k 0} {$k<4*$d} {incr k} {lappend down {*}[get_pins [format {%s/down[%d]} $leaf $k]]}
        set up {}
        for {set k 0} {$k<4*$u} {incr k} {lappend up {*}[get_pins [format {%s/up[%d]} $leaf $k]]}
        set_property RT_BANDWIDTH_DOWNLINKS $down [get_cells $leaf]
        set_property RT_BANDWIDTH_UPLINKS $up [get_cells $leaf]
        set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells $leaf]
    }
}

# A leaf rack stands two groups one above the other; a group is its panels (2U each) and then its
# four leaves (2U each): group g from U 1+g*(2*PAIRS+8).
current_block sr_leaf_rack {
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
current_block sr_eor_rack {
    for {set x 0} {[get_cells [format {trays[%d]/tray} $x]] ne {}} {incr x} {
        set_property RT_RACK_U [expr {1+$x}] [get_cells [format {trays[%d]/tray} $x]]
    }
}

# The spine rack: spine s is a frame at U 1+2s and the spine above it.
current_block sr_spine_rack {
    for {set s 0} {[get_cells [format {spines[%d]/spine} $s]] ne {}} {incr s} {
        set_property RT_RACK_U [expr {1+2*$s}] [get_cells [format {spines[%d]/frame} $s]]
        set_property RT_RACK_U [expr {2+2*$s}] [get_cells [format {spines[%d]/spine} $s]]
    }
}

# The row's piece of plane P: one lane of every node of the row.
current_block sr_row {
    set racks 0
    while {[get_cells [format {node_racks[%d]/rack} $racks]] ne {}} {incr racks}
    set nodes 0
    while {[get_cells [format {node_racks[0]/rack/nodes[%d]/node} $nodes]] ne {}} {incr nodes}
    set trunks 0
    while {[get_cells [format {node_racks[0]/rack/trunks[%d]/trunk} $trunks]] ne {}} {incr trunks}
    for {set P 0} {$P<4*$trunks} {incr P} {
        set p [expr {$P/4}]
        set o [expr {$P%4}]
        set pins {}
        for {set r 0} {$r<$racks} {incr r} {
            for {set n 0} {$n<$nodes} {incr n} {
                set i [expr {($nodes*($r%2)+$n)%4}]
                set y [expr {($o-$i+4)%4}]
                lappend pins {*}[get_pins [format {node_racks[%d]/rack/nodes[%d]/node/p[%d]} $r $n [expr {4*$p+$y}]]]
            }
        }
        create_network_domain plane$P
        set_property RT_REACHABILITY_TERMINALS $pins [get_domains plane$P]
    }
}

# The site: plane P over both rows. Two network hops between leaves (leaf, spine, leaf) is
# NIC, leaf, spine, leaf, NIC: four links and three forwarding devices of two internal hops each,
# 10 graph-edge hops; a lane link through panels and cables counts as one link. The latency bound is
# configured intent: 30 microseconds between the two furthest nodes of a plane.
current_block sr_site {
    set rows 0
    while {[get_cells [format {rows[%d]/row} $rows]] ne {}} {incr rows}
    set trunks 0
    while {[get_cells [format {rows[0]/row/node_racks[0]/rack/trunks[%d]/trunk} $trunks]] ne {}} {incr trunks}
    for {set P 0} {$P<4*$trunks} {incr P} {
        set pieces {}
        for {set r 0} {$r<$rows} {incr r} {lappend pieces {*}[get_domains [format {rows[%d]/row:plane%d} $r $P]]}
        create_network_domain plane$P
        set_property RT_REACHABILITY_TERMINALS $pieces [get_domains plane$P]
        set_property RT_MAX_HOP_COUNT 10 [get_domains plane$P]
        set_property RT_MAX_LATENCY_PS 30000000 [get_domains plane$P]
    }
}
