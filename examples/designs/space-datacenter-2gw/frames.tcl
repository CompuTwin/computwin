# Regular truncated icosahedron, edge 260 m. As in oriented-frames, axis
# components {a b} mean a + b*phi. Each origin is on the radiator surface.
# The local +y direction is the outward normal. See README for the formulas.
current_block space_shell {
    # face 0, pentagon, normal {0 1 {0 1}}
    set_property RT_POSITION_MM {0 318138 514758} [get_cells {faces[0]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 1 {0 1}}} [get_cells {faces[0]/pod}]
    # face 1, pentagon, normal {0 1 {0 -1}}
    set_property RT_POSITION_MM {0 318138 -514758} [get_cells {faces[1]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 1 {0 -1}}} [get_cells {faces[1]/pod}]
    # face 2, pentagon, normal {0 -1 {0 1}}
    set_property RT_POSITION_MM {0 -318138 514758} [get_cells {faces[2]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 -1 {0 1}}} [get_cells {faces[2]/pod}]
    # face 3, pentagon, normal {0 -1 {0 -1}}
    set_property RT_POSITION_MM {0 -318138 -514758} [get_cells {faces[3]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 -1 {0 -1}}} [get_cells {faces[3]/pod}]
    # face 4, pentagon, normal {{0 1} 0 1}
    set_property RT_POSITION_MM {514758 0 318138} [get_cells {faces[4]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{0 1} 0 1}} [get_cells {faces[4]/pod}]
    # face 5, pentagon, normal {{0 -1} 0 1}
    set_property RT_POSITION_MM {-514758 0 318138} [get_cells {faces[5]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{0 -1} 0 1}} [get_cells {faces[5]/pod}]
    # face 6, pentagon, normal {{0 1} 0 -1}
    set_property RT_POSITION_MM {514758 0 -318138} [get_cells {faces[6]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{0 1} 0 -1}} [get_cells {faces[6]/pod}]
    # face 7, pentagon, normal {{0 -1} 0 -1}
    set_property RT_POSITION_MM {-514758 0 -318138} [get_cells {faces[7]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{0 -1} 0 -1}} [get_cells {faces[7]/pod}]
    # face 8, pentagon, normal {1 {0 1} 0}
    set_property RT_POSITION_MM {318138 514758 0} [get_cells {faces[8]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {1 {0 1} 0}} [get_cells {faces[8]/pod}]
    # face 9, pentagon, normal {1 {0 -1} 0}
    set_property RT_POSITION_MM {318138 -514758 0} [get_cells {faces[9]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {1 {0 -1} 0}} [get_cells {faces[9]/pod}]
    # face 10, pentagon, normal {-1 {0 1} 0}
    set_property RT_POSITION_MM {-318138 514758 0} [get_cells {faces[10]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {-1 {0 1} 0}} [get_cells {faces[10]/pod}]
    # face 11, pentagon, normal {-1 {0 -1} 0}
    set_property RT_POSITION_MM {-318138 -514758 0} [get_cells {faces[11]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {-1 {0 -1} 0}} [get_cells {faces[11]/pod}]
    # face 12, hexagon, normal {0 {0 1} {-1 1}}
    set_property RT_POSITION_MM {0 550689 210344} [get_cells {faces[12]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 {0 1} {-1 1}}} [get_cells {faces[12]/pod}]
    # face 13, hexagon, normal {0 {0 1} {1 -1}}
    set_property RT_POSITION_MM {0 550689 -210344} [get_cells {faces[13]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 {0 1} {1 -1}}} [get_cells {faces[13]/pod}]
    # face 14, hexagon, normal {0 {0 -1} {-1 1}}
    set_property RT_POSITION_MM {0 -550689 210344} [get_cells {faces[14]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 {0 -1} {-1 1}}} [get_cells {faces[14]/pod}]
    # face 15, hexagon, normal {0 {0 -1} {1 -1}}
    set_property RT_POSITION_MM {0 -550689 -210344} [get_cells {faces[15]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 {0 -1} {1 -1}}} [get_cells {faces[15]/pod}]
    # face 16, hexagon, normal {{-1 1} 0 {0 1}}
    set_property RT_POSITION_MM {210344 0 550689} [get_cells {faces[16]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{-1 1} 0 {0 1}}} [get_cells {faces[16]/pod}]
    # face 17, hexagon, normal {{1 -1} 0 {0 1}}
    set_property RT_POSITION_MM {-210344 0 550689} [get_cells {faces[17]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{1 -1} 0 {0 1}}} [get_cells {faces[17]/pod}]
    # face 18, hexagon, normal {{-1 1} 0 {0 -1}}
    set_property RT_POSITION_MM {210344 0 -550689} [get_cells {faces[18]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{-1 1} 0 {0 -1}}} [get_cells {faces[18]/pod}]
    # face 19, hexagon, normal {{1 -1} 0 {0 -1}}
    set_property RT_POSITION_MM {-210344 0 -550689} [get_cells {faces[19]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{1 -1} 0 {0 -1}}} [get_cells {faces[19]/pod}]
    # face 20, hexagon, normal {{0 1} {-1 1} 0}
    set_property RT_POSITION_MM {550689 210344 0} [get_cells {faces[20]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {{0 1} {-1 1} 0}} [get_cells {faces[20]/pod}]
    # face 21, hexagon, normal {{0 1} {1 -1} 0}
    set_property RT_POSITION_MM {550689 -210344 0} [get_cells {faces[21]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {{0 1} {1 -1} 0}} [get_cells {faces[21]/pod}]
    # face 22, hexagon, normal {{0 -1} {-1 1} 0}
    set_property RT_POSITION_MM {-550689 210344 0} [get_cells {faces[22]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {{0 -1} {-1 1} 0}} [get_cells {faces[22]/pod}]
    # face 23, hexagon, normal {{0 -1} {1 -1} 0}
    set_property RT_POSITION_MM {-550689 -210344 0} [get_cells {faces[23]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {{0 -1} {1 -1} 0}} [get_cells {faces[23]/pod}]
    # face 24, hexagon, normal {1 1 1}
    set_property RT_POSITION_MM {340344 340344 340344} [get_cells {faces[24]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 -1 0} y {1 1 1}} [get_cells {faces[24]/pod}]
    # face 25, hexagon, normal {1 1 -1}
    set_property RT_POSITION_MM {340344 340344 -340344} [get_cells {faces[25]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 -1 0} y {1 1 -1}} [get_cells {faces[25]/pod}]
    # face 26, hexagon, normal {1 -1 1}
    set_property RT_POSITION_MM {340344 -340344 340344} [get_cells {faces[26]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 1 0} y {1 -1 1}} [get_cells {faces[26]/pod}]
    # face 27, hexagon, normal {1 -1 -1}
    set_property RT_POSITION_MM {340344 -340344 -340344} [get_cells {faces[27]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 1 0} y {1 -1 -1}} [get_cells {faces[27]/pod}]
    # face 28, hexagon, normal {-1 1 1}
    set_property RT_POSITION_MM {-340344 340344 340344} [get_cells {faces[28]/pod}]
    set_property RT_ORIENTATION_AXES {x {-1 -1 0} y {-1 1 1}} [get_cells {faces[28]/pod}]
    # face 29, hexagon, normal {-1 1 -1}
    set_property RT_POSITION_MM {-340344 340344 -340344} [get_cells {faces[29]/pod}]
    set_property RT_ORIENTATION_AXES {x {-1 -1 0} y {-1 1 -1}} [get_cells {faces[29]/pod}]
    # face 30, hexagon, normal {-1 -1 1}
    set_property RT_POSITION_MM {-340344 -340344 340344} [get_cells {faces[30]/pod}]
    set_property RT_ORIENTATION_AXES {x {-1 1 0} y {-1 -1 1}} [get_cells {faces[30]/pod}]
    # face 31, hexagon, normal {-1 -1 -1}
    set_property RT_POSITION_MM {-340344 -340344 -340344} [get_cells {faces[31]/pod}]
    set_property RT_ORIENTATION_AXES {x {-1 1 0} y {-1 -1 -1}} [get_cells {faces[31]/pod}]
}
