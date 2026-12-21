# Original Dragonfly placement (El Capitan): group g sits in hall column g%8 and
# row g/8 (the source's rows_per_hall is its group column count). Group
# pitch is (16 compute + 32 router racks + 1 gap) x 600 mm, row pitch
# 2400 mm, rack pitch 600 mm. Group g holds 11136/88 computers, plus one
# for the lowest 11136%88 groups, in 8-computer racks; its router racks
# follow its own compute racks. Top-down slots normalized to bottom-up rack
# units; device and connector XYZ stay unknown.
# One reachability domain holds every computer NIC.
# Authored per module (RT-ARCH-834): a `current_block <module>` body runs once per distinct term of
# that module and the build repeats its clauses over every placement. Paths and positions are
# relative to the block (a rack in its group, a group in its hall), a block counts its own children
# instead of testing an index of anything above it (the last compute rack of a group may be partial,
# and groups differ by one computer: other terms of the rack and the group), and the blocks are
# listed from the rack up (any order works). The domain `fabric` is declared piecewise: a compute
# rack holds the pieces of its computers' NICs, a group collects its racks', and the hall, the
# deepest scope holding the NICs of every computer, owns it as `DC/HALL:fabric` over all groups. A
# block whose terminals lie in one child scope (a group of one rack, a hall of one group) declares
# no domain and its parent takes the piece from below.
# The hall frames each group at ((g % columns) x pitch, 0, (g / columns) x 2400 mm): the pitch is
# the widest group (its compute racks, its router racks and a one-rack gap) x 600 mm, read from the
# groups themselves; the group places its router racks after its own compute racks. No count of the
# design is written as a number here.

current_block rt_sdf_compute_rack {
    set nodes [llength [get_cells -regexp {^nodes\[[0-9]+\]/node$}]]
    set_property RT_RACK_U 41 [get_cells panel]
    # Computer n hangs 2n+2 U below the panel in every rack. The original's partial final rack
    # instead overlaps its last computer with the panel; that source defect is not reproduced.
    for {set n 0} {$n<$nodes} {incr n} {
        set_property RT_RACK_U [expr {41-2*($n+1)}] [get_cells [format {nodes[%d]/node} $n]]
    }
    # NIC of every computer of the rack: the rack's piece of the domain.
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS [get_pins -glob {nodes\[*\]/node/p\[*\]}] [get_domains fabric]
}

current_block rt_sdf_switch_rack {
    set_property RT_RACK_U 40 [get_cells panel]
    set_property RT_RACK_U 39 [get_cells group]
}

# A group: compute racks at r x 600 mm, then its router racks after them.
current_block rt_sdf_group {
    set racks [llength [get_cells -regexp {^racks\[[0-9]+\]/rack$}]]
    set switches [llength [get_cells -regexp {^switches\[[0-9]+\]/rack$}]]
    set pieces {}
    for {set r 0} {$r<$racks} {incr r} {
        set rack [format {racks[%d]/rack} $r]
        set_property RT_POSITION_MM [list [expr {$r*600}] 0 0] [get_cells $rack]
        lappend pieces {*}[get_domains [format {%s:fabric} $rack]]
    }
    for {set s 0} {$s<$switches} {incr s} {
        set_property RT_POSITION_MM [list [expr {($racks+$s)*600}] 0 0] [get_cells [format {switches[%d]/rack} $s]]
    }
    # The group's piece: its racks' pieces. A group of one rack holds the terminals of one child
    # scope, so it declares nothing and the rack's own domain stands for the group.
    if {$racks > 1} {
        create_network_domain fabric
        set_property RT_REACHABILITY_TERMINALS $pieces [get_domains fabric]
    }
}

current_block rt_sdf_hall {
    set columns 8
    set groups [llength [get_cells -regexp {^groups\[[0-9]+\]/group$}]]
    # The group pitch: the widest group, its compute racks, its router racks and one gap rack.
    set widest 0
    for {set g 0} {$g<$groups} {incr g} {
        set racks 0
        while {[get_cells [format {groups[%d]/group/racks[%d]/rack} $g $racks]] ne {}} {incr racks}
        set switches 0
        while {[get_cells [format {groups[%d]/group/switches[%d]/rack} $g $switches]] ne {}} {incr switches}
        if {$racks+$switches+1 > $widest} {set widest [expr {$racks+$switches+1}]}
    }
    set pieces {}
    for {set g 0} {$g<$groups} {incr g} {
        set group [format {groups[%d]/group} $g]
        set_property RT_POSITION_MM [list [expr {($g%$columns)*$widest*600}] 0 [expr {($g/$columns)*2400}]] [get_cells $group]
        # A group of one rack declares no domain: the rack's stands for it.
        if {[get_cells [format {%s/racks[1]/rack} $group]] ne {}} {
            lappend pieces {*}[get_domains [format {%s:fabric} $group]]
        } else {
            lappend pieces {*}[get_domains [format {%s/racks[0]/rack:fabric} $group]]
        }
    }
    # NIC of every computer of every group: the hall owns the domain. A hall of one group holds the
    # terminals of one child scope and declares nothing.
    if {$groups > 1} {
        create_network_domain fabric
        set_property RT_REACHABILITY_TERMINALS $pieces [get_domains fabric]
    }
}
