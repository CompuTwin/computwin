# Striped plane contract (RT-ARCH-742): plane i is lane i of every endpoint's breakout assembly
# plus the switch (and rack) of plane i. The closure rule adds the switch at each lane's far
# end, so a lane that lands on another plane's switch makes that switch shared.
set planes [llength [get_cells -regexp {^(separate/planes|shared/chassis/sw)\[[0-9]+\]/(rack/)?switch$}]]
set shared [expr {[llength [get_cells shared/chassis]] > 0}]

for {set i 0} {$i < $planes} {incr i} {
    set p [create_plane stripe$i]
    set_property RT_PLANE_ELEMENTS [get_lanes -regexp {^nodes\[[0-9]+\]/breakout$} -index $i] $p
    if {$shared} {
        set switch [format {shared/chassis/sw[%d]/switch} $i]
        set rack shared/chassis
    } else {
        set switch [format {separate/planes[%d]/rack/switch} $i]
        set rack [format {separate/planes[%d]/rack} $i]
    }
    set_property RT_PLANE_ELEMENTS [concat [get_cells $switch] [get_cells $rack]] $p
}

set c [create_contract striped]
set_property RT_CONTRACT_PLANES   [get_planes -glob {stripe*}] $c
set_property RT_CONTRACT_DISJOINT {switch crossbar cable lane rack} $c
