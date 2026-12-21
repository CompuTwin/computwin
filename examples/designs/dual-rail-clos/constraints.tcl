# Placement, power and plane domains for two facing rows of desk-scale racks.
#
# Rack k of row r stands at x = 100 k mm, z = 200 r mm (racks about 95 mm
# wide and 100 mm deep, with a 100 mm aisle between the rows): leaf racks in
# slots 0-3, the row's spine rack in slot 4. Rack units are 12.7 mm "nano-U"
# tray slots counted from the bottom (U1). Switch trays sit at the bottom so trunks drop straight into the
# under-floor channel.
#
# The plane contract (the two planes share no switch, cable or lane) is declared in
# constraints-contract.tcl, loaded after this file by every manifest here.
#
# A switch tray is one Cmod A7 (devices.v) or two Pico 2 halves h0 and h1
# (devices-pico.v). The two Pico 2 boards sit side by side on one tray, but
# CompuTwin allows one device per rack unit, so only h0 is placed
# (COMPUTWIN-NOTES.md note 28). Both halves count toward the power budget.
current_block px_hall {
    set_property RT_POSITION_MM {0 0 200} [get_cells {rows[1]/row}]
}
current_block px_leaf_rack {
    set placed {}
    if {[llength [get_cells leaf_a/h0]]} {set placed /h0}
    set_property RT_RACK_U 1 [get_cells leaf_a$placed]
    set_property RT_RACK_U 2 [get_cells leaf_b$placed]
    for {set t 0} {$t < 8} {incr t} {
        set_property RT_RACK_U [expr {3+$t}] [get_cells [format {trays[%d]/node} $t]]
    }
}
current_block px_spine_rack {
    set placed {}
    if {[llength [get_cells {spines[0]/spine/h0}]]} {set placed /h0}
    for {set s 0} {$s < 8} {incr s} {
        set_property RT_RACK_U [expr {2+$s}] [get_cells [format {spines[%d]/spine%s} $s $placed]]
    }
}
current_block px_row {
    set halves [list {}]
    set spine_supply_mw 30000
    if {[llength [get_cells {leaf_racks[0]/rack/leaf_a/h0}]]} {
        set halves {/h0 /h1}
        set spine_supply_mw 15000
    }
    for {set k 0} {$k < 4} {incr k} {
        set name [format {leaf_racks[%d]/rack} $k]
        set rack [get_cells $name]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$k*100}] 0 0] $rack
        set members {}
        foreach h $halves {
            lappend members {*}[get_cells $name/leaf_a$h] {*}[get_cells $name/leaf_b$h]
        }
        for {set t 0} {$t < 8} {incr t} {
            lappend members {*}[get_cells [format {%s/trays[%d]/node} $name $t]]
        }
        set_property RT_POWER_MEMBERS $members $rack
        set_property RT_MAX_POWER_MILLIWATTS 15000 $rack
    }
    set rack [get_cells spine_rack]
    set_property RT_ROW [current_block] $rack
    set_property RT_POSITION_MM {400 0 0} $rack
    set members {}
    for {set s 0} {$s < 8} {incr s} {
        foreach h $halves {
            lappend members {*}[get_cells [format {spine_rack/spines[%d]/spine%s} $s $h]]
        }
    }
    set_property RT_POWER_MEMBERS $members $rack
    set_property RT_MAX_POWER_MILLIWATTS $spine_supply_mw $rack
}

set management [expr {[llength [get_cells -regexp {^services/host$}]] > 0}]

# The two planes are independent: every node has one terminal in each, and no
# path crosses between planes. Each plane is a reachability domain: all 64
# nodes (and the management host, when present) must reach each other
# within it.
foreach plane {a b} {
    set members {}
    for {set n 0} {$n < 64} {incr n} {
        lappend members {*}[get_pins [format {hall/rows[%d]/row/leaf_racks[%d]/rack/trays[%d]/node/uart_%s} \
            [expr {$n / 32}] [expr {($n / 8) % 4}] [expr {$n % 8}] $plane]]
    }
    if {$management} {
        lappend members {*}[get_pins services/host/uart_$plane]
    }
    create_network_domain plane_$plane
    set_property RT_REACHABILITY_TERMINALS $members [get_domains plane_$plane]
}
