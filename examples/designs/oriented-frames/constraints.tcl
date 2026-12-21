# The 32 faces of a buckyball (a truncated icosahedron) of edge 81300 mm: 12 pentagons and 20
# hexagons, each carrying one pod. A pod's own +y is its face's outward normal and its +x lies in
# the face; its +z is x cross y. RT_ORIENTATION_AXES gives where the pod's +x and +y point; a
# component is an integer, or {a b} for a + b*phi (phi the golden ratio), so every direction is
# exact and the engine checks that each pair is orthogonal.
#
#   pentagon normals: the cyclic permutations of (0, +-1, +-phi); x = (1, 0, 0) for (0, 1, phi)
#   hexagon normals:  (+-1, +-1, +-1), x = (1, -1, 0) for (1, 1, 1);
#                     the cyclic permutations of (0, +-phi, +-(phi - 1)), x = (1, 0, 0) for (0, phi, phi - 1)
#   the same sign changes and cyclic permutation are applied to the pair (normal, x).
#
# The position of a pod is its face centre, the distance of the face plane times the unit normal,
# rounded once to whole millimeters (computed outside the script; it is authored as integers):
#   hexagon  a (3 sqrt 3 + sqrt 15) / 4              = 184330.185 mm
#   pentagon a sqrt((125 + 41 sqrt 5) / 10) / 2      = 189220.745 mm
current_block od_shell {
    # face 0, pentagon, normal {0 1 {0 1}}
    set_property RT_POSITION_MM {0 99479 160961} [get_cells {faces[0]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 1 {0 1}}} [get_cells {faces[0]/pod}]
    # face 1, pentagon, normal {0 1 {0 -1}}
    set_property RT_POSITION_MM {0 99479 -160961} [get_cells {faces[1]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 1 {0 -1}}} [get_cells {faces[1]/pod}]
    # face 2, pentagon, normal {0 -1 {0 1}}
    set_property RT_POSITION_MM {0 -99479 160961} [get_cells {faces[2]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 -1 {0 1}}} [get_cells {faces[2]/pod}]
    # face 3, pentagon, normal {0 -1 {0 -1}}
    set_property RT_POSITION_MM {0 -99479 -160961} [get_cells {faces[3]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 -1 {0 -1}}} [get_cells {faces[3]/pod}]
    # face 4, pentagon, normal {{0 1} 0 1}
    set_property RT_POSITION_MM {160961 0 99479} [get_cells {faces[4]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{0 1} 0 1}} [get_cells {faces[4]/pod}]
    # face 5, pentagon, normal {{0 -1} 0 1}
    set_property RT_POSITION_MM {-160961 0 99479} [get_cells {faces[5]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{0 -1} 0 1}} [get_cells {faces[5]/pod}]
    # face 6, pentagon, normal {{0 1} 0 -1}
    set_property RT_POSITION_MM {160961 0 -99479} [get_cells {faces[6]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{0 1} 0 -1}} [get_cells {faces[6]/pod}]
    # face 7, pentagon, normal {{0 -1} 0 -1}
    set_property RT_POSITION_MM {-160961 0 -99479} [get_cells {faces[7]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{0 -1} 0 -1}} [get_cells {faces[7]/pod}]
    # face 8, pentagon, normal {1 {0 1} 0}
    set_property RT_POSITION_MM {99479 160961 0} [get_cells {faces[8]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {1 {0 1} 0}} [get_cells {faces[8]/pod}]
    # face 9, pentagon, normal {1 {0 -1} 0}
    set_property RT_POSITION_MM {99479 -160961 0} [get_cells {faces[9]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {1 {0 -1} 0}} [get_cells {faces[9]/pod}]
    # face 10, pentagon, normal {-1 {0 1} 0}
    set_property RT_POSITION_MM {-99479 160961 0} [get_cells {faces[10]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {-1 {0 1} 0}} [get_cells {faces[10]/pod}]
    # face 11, pentagon, normal {-1 {0 -1} 0}
    set_property RT_POSITION_MM {-99479 -160961 0} [get_cells {faces[11]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {-1 {0 -1} 0}} [get_cells {faces[11]/pod}]
    # face 12, hexagon, normal {0 {0 1} {-1 1}}
    set_property RT_POSITION_MM {0 172196 65773} [get_cells {faces[12]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 {0 1} {-1 1}}} [get_cells {faces[12]/pod}]
    # face 13, hexagon, normal {0 {0 1} {1 -1}}
    set_property RT_POSITION_MM {0 172196 -65773} [get_cells {faces[13]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 {0 1} {1 -1}}} [get_cells {faces[13]/pod}]
    # face 14, hexagon, normal {0 {0 -1} {-1 1}}
    set_property RT_POSITION_MM {0 -172196 65773} [get_cells {faces[14]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 {0 -1} {-1 1}}} [get_cells {faces[14]/pod}]
    # face 15, hexagon, normal {0 {0 -1} {1 -1}}
    set_property RT_POSITION_MM {0 -172196 -65773} [get_cells {faces[15]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 0 0} y {0 {0 -1} {1 -1}}} [get_cells {faces[15]/pod}]
    # face 16, hexagon, normal {{-1 1} 0 {0 1}}
    set_property RT_POSITION_MM {65773 0 172196} [get_cells {faces[16]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{-1 1} 0 {0 1}}} [get_cells {faces[16]/pod}]
    # face 17, hexagon, normal {{1 -1} 0 {0 1}}
    set_property RT_POSITION_MM {-65773 0 172196} [get_cells {faces[17]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{1 -1} 0 {0 1}}} [get_cells {faces[17]/pod}]
    # face 18, hexagon, normal {{-1 1} 0 {0 -1}}
    set_property RT_POSITION_MM {65773 0 -172196} [get_cells {faces[18]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{-1 1} 0 {0 -1}}} [get_cells {faces[18]/pod}]
    # face 19, hexagon, normal {{1 -1} 0 {0 -1}}
    set_property RT_POSITION_MM {-65773 0 -172196} [get_cells {faces[19]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 1 0} y {{1 -1} 0 {0 -1}}} [get_cells {faces[19]/pod}]
    # face 20, hexagon, normal {{0 1} {-1 1} 0}
    set_property RT_POSITION_MM {172196 65773 0} [get_cells {faces[20]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {{0 1} {-1 1} 0}} [get_cells {faces[20]/pod}]
    # face 21, hexagon, normal {{0 1} {1 -1} 0}
    set_property RT_POSITION_MM {172196 -65773 0} [get_cells {faces[21]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {{0 1} {1 -1} 0}} [get_cells {faces[21]/pod}]
    # face 22, hexagon, normal {{0 -1} {-1 1} 0}
    set_property RT_POSITION_MM {-172196 65773 0} [get_cells {faces[22]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {{0 -1} {-1 1} 0}} [get_cells {faces[22]/pod}]
    # face 23, hexagon, normal {{0 -1} {1 -1} 0}
    set_property RT_POSITION_MM {-172196 -65773 0} [get_cells {faces[23]/pod}]
    set_property RT_ORIENTATION_AXES {x {0 0 1} y {{0 -1} {1 -1} 0}} [get_cells {faces[23]/pod}]
    # face 24, hexagon, normal {1 1 1}
    set_property RT_POSITION_MM {106423 106423 106423} [get_cells {faces[24]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 -1 0} y {1 1 1}} [get_cells {faces[24]/pod}]
    # face 25, hexagon, normal {1 1 -1}
    set_property RT_POSITION_MM {106423 106423 -106423} [get_cells {faces[25]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 -1 0} y {1 1 -1}} [get_cells {faces[25]/pod}]
    # face 26, hexagon, normal {1 -1 1}
    set_property RT_POSITION_MM {106423 -106423 106423} [get_cells {faces[26]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 1 0} y {1 -1 1}} [get_cells {faces[26]/pod}]
    # face 27, hexagon, normal {1 -1 -1}
    set_property RT_POSITION_MM {106423 -106423 -106423} [get_cells {faces[27]/pod}]
    set_property RT_ORIENTATION_AXES {x {1 1 0} y {1 -1 -1}} [get_cells {faces[27]/pod}]
    # face 28, hexagon, normal {-1 1 1}
    set_property RT_POSITION_MM {-106423 106423 106423} [get_cells {faces[28]/pod}]
    set_property RT_ORIENTATION_AXES {x {-1 -1 0} y {-1 1 1}} [get_cells {faces[28]/pod}]
    # face 29, hexagon, normal {-1 1 -1}
    set_property RT_POSITION_MM {-106423 106423 -106423} [get_cells {faces[29]/pod}]
    set_property RT_ORIENTATION_AXES {x {-1 -1 0} y {-1 1 -1}} [get_cells {faces[29]/pod}]
    # face 30, hexagon, normal {-1 -1 1}
    set_property RT_POSITION_MM {-106423 -106423 106423} [get_cells {faces[30]/pod}]
    set_property RT_ORIENTATION_AXES {x {-1 1 0} y {-1 -1 1}} [get_cells {faces[30]/pod}]
    # face 31, hexagon, normal {-1 -1 -1}
    set_property RT_POSITION_MM {-106423 -106423 -106423} [get_cells {faces[31]/pod}]
    set_property RT_ORIENTATION_AXES {x {-1 1 0} y {-1 -1 -1}} [get_cells {faces[31]/pod}]
}

# Inside a pod: the computer and the leaf switch at positions of the pod's own frame, in whole millimeters. The pod is
# one block type placed 32 times; these two frames are authored once.
current_block od_pod {
    set_property RT_POSITION_MM {1200 300 -700} [get_cells node]
    set_property RT_POSITION_MM {-1200 900 700} [get_cells leaf]
}
