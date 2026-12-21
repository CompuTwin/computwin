# Work in each face's tangent plane. All units are millimeters.
current_block space_pod {
    set n [llength [get_cells -regexp {^banks\[[0-9]+\]/slots\[[0-9]+\]/rack$}]]
    set cols [llength [get_cells -regexp {^banks\[0\]/slots\[[0-9]+\]/rack$}]]
    set rows [expr {$n / $cols}]
    for {set b 0} {$b < $n} {incr b} {
        set x [expr {(2*($b%$cols) - $cols + 1)*2500}]
        set z [expr {(2*($b/$cols) - $rows + 1)*2500}]
        set_property RT_POSITION_MM [list $x -30000 $z] [get_cells [format {banks[%d]/slots[%d]/rack} [expr {$b/$cols}] [expr {$b%$cols}]]]
    }
    set_property RT_POSITION_MM {-3000 -20000 0} [get_cells {planes[0]/rack}]
    set_property RT_POSITION_MM {3000 -20000 0} [get_cells {planes[1]/rack}]
}

current_block space_core {
    for {set s 0} {$s < 4} {incr s} {
        set_property RT_POSITION_MM [list [expr {($s*2-3)*2000}] 0 0] [get_cells [format {spines[%d]/rack} $s]]
    }
}
current_block space_shell {
    set_property RT_POSITION_MM {0 0 -6000} [get_cells {hemispheres[0]/core}]
    set_property RT_POSITION_MM {0 0 6000} [get_cells {hemispheres[1]/core}]
    set_property RT_ROTATION_DEG 180 [get_cells {hemispheres[1]/core}]
}

# This inclusive system cap covers every compute, local services and core rack exactly once.
set loads [get_cells -regexp {^shell/(faces\[[0-9]+\]/pod/(banks\[[0-9]+\]/slots|planes)|hemispheres\[[01]\]/core/spines)\[[0-9]+\]/rack$}]
set_property RT_POWER_MEMBERS $loads [get_cells shell]
set_property RT_MAX_POWER_MILLIWATTS 2000000000000 [get_cells shell]

foreach p {0 1} {
    set members [get_pins -regexp [format {^shell/faces\[[0-9]+\]/pod/banks\[[0-9]+\]/slots\[[0-9]+\]/rack/node/p\[%d\]$} $p]]
    set d [create_network_domain plane$p]
    set_property RT_REACHABILITY_TERMINALS $members $d
    set_property RT_MAX_HOP_COUNT 10 $d
    set_property RT_MAX_LATENCY_PS 10000000 $d
    set_property RT_MAX_LATENCY_PATH_SPREAD_PS 0 $d
    set_property RT_PLANE_FROM_DOMAIN $d [create_plane plane$p]
}
set isolation [create_contract radial_fabrics]
set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $isolation
set_property RT_CONTRACT_DISJOINT {switch cable} $isolation
