# One reachability domain per net with two or more pads: every pad on it must reach the others,
# and validate requires the design to split into exactly these nets.
create_network_domain net_GND
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {board/U1/p5}] [get_pins {board/U1/pEP}] [get_pins {board/C1/p2}] [get_pins {board/C2/p2}]] [get_domains net_GND]
create_network_domain net_SIG
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {board/U1/p2}] [get_pins {board/C2/p1}] [get_pins {board/R1/p2}]] [get_domains net_SIG]
create_network_domain net_VCC
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {board/U1/p1}] [get_pins {board/C1/p1}] [get_pins {board/R1/p1}]] [get_domains net_VCC]

current_block bp_board {
    # Finding 3: where each part sits on the board, {x_mm y_mm rotation_deg side}.
    set_property RT_PLACEMENT {8.25 7.4 0 top} [get_cells U1]
    set_property RT_PLACEMENT {6.75 2.7 90 top} [get_cells C1]
    set_property RT_PLACEMENT {9.15 2.7 0 bottom} [get_cells C2]
    set_property RT_PLACEMENT {11.65 1.25 -45.5 top} [get_cells R1]
    set_property RT_PLACEMENT {1 1 0 top} [get_cells H1]

    # Finding 6: the two QFN pads left open on purpose.
    set_property RT_NO_CONNECT true [concat [get_pins {U1/p3}] [get_pins {U1/p4}]]
}
