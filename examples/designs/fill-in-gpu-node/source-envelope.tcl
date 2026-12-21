# Original envelope: rack FillIn at the origin; the 1U node0 and node1 trays are
# the original's top-down slots U4 and U3 of the 4U rack, each holding one
# 1U accelerator placeholder.
set_property RT_POSITION_MM {0 0 0} [get_cells Lab/FillIn]
set_property RT_RACK_U 4 [get_cells Lab/FillIn/node0/accelerator]
set_property RT_RACK_U 3 [get_cells Lab/FillIn/node1/accelerator]
