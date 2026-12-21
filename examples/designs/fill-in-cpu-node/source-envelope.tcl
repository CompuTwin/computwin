# Original envelope: rack FillIn at the origin; the 1U machine tray is the
# original's top-down first slot of the 4U rack, U4, and its 1U host shares it.
set_property RT_POSITION_MM {0 0 0} [get_cells Lab/FillIn]
set_property RT_RACK_U 4 [get_cells Lab/FillIn/machine/host]
