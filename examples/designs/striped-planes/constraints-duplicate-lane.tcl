# Mutation: stripe 1 also takes lane 0 of endpoint 0's breakout, which stripe 0 already owns.
set_property RT_PLANE_ELEMENTS [get_lanes {nodes[0]/breakout} -index 0] [get_planes stripe1]
