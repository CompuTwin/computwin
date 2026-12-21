# Rack coordinates from the original's hierarchy: ROW_A at the origin, compute racks
# every 0.6 m from x=0 and tier-0 racks every 0.6 m from x=4.8 m. The original states
# no rack-unit elevations, so no device is pinned to a rack unit.
current_block rt_gb200p_row {
    for {set r 0} {$r < 8} {incr r} {
        set rack [get_cells [format {gpu_racks[%d]/unit} $r]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {$r*600}] 0 0] $rack
    }
    for {set k 0} {$k < 2} {incr k} {
        set rack [get_cells [format {t0_racks[%d]/unit} $k]]
        set_property RT_ROW [current_block] $rack
        set_property RT_POSITION_MM [list [expr {4800+$k*600}] 0 0] $rack
    }
}

# The original has one switch tier and no inter-switch links, so each tier-0 switch
# is its own reachability island. Plane n (compute NIC n, faces 2n and 2n+1) owns
# tier-0 rack n/2 switches 5*(n%2)..5*(n%2)+4; face c of tray t reaches the plane's
# switch (2*t+c)%5. One domain per switch states exactly that reachability.
set row {DC1/ROW_A}
for {set k 0} {$k<2} {incr k} {
    for {set i 0} {$i<10} {incr i} {set pins($k,$i) {}}
}
for {set r 0} {$r<8} {incr r} {
    set rack [format {%s/gpu_racks[%d]/unit} $row $r]
    for {set t 0} {$t<18} {incr t} {
        set computer [format {%s/trays[%d]/unit} $rack $t]
        foreach n {0 1 2 3} {
            foreach c {0 1} {
                set switch [expr {5*($n%2)+(2*$t+$c)%5}]
                lappend pins([expr {$n/2}],$switch) {*}[get_pins [format {%s/uplink[%d]} $computer [expr {2*$n+$c}]]]
            }
        }
    }
}
for {set k 0} {$k<2} {incr k} {
    for {set i 0} {$i<10} {incr i} {
        create_network_domain t0_rack${k}_sw$i
        set_property RT_REACHABILITY_TERMINALS $pins($k,$i) [get_domains t0_rack${k}_sw$i]
    }
}
