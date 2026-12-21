# The original's PDU A (80 kW, selector DC/HALL/ROW_*) as an explicit native cap.
# Row power is unknown in the original, so admission must reject this cap.
set_property RT_POWER_MEMBERS [get_cells DC/HALL/ROW_0] [get_cells DC/HALL]
set_property RT_MAX_POWER_MILLIWATTS 80000000 [get_cells DC/HALL]
