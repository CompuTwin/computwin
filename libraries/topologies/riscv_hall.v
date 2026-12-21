// Structural two-tier hall; all board NICs attach directly to row-local leaves.
(* rt_spec="configured.riscv-hall.row.v1" *)
module rt_riscv_hall_compute_row #(parameter LEAVES=2,SPINES=2,TRAYS=2,BOARDS=2,CHIPS=2)
    (inout wire [LEAVES*SPINES-1:0] uplinks);
    wire [8*TRAYS*BOARDS-1:0] boards;
    wire [36*LEAVES-1:0] leaf_ports;
    genvar k,l,q,s;
    for(k=0;k<8;k=k+1) begin:racks
        if(TRAYS==1 && BOARDS==1) begin:p11
            rt_riscv_hall_compute_rack_11 #(.CHIPS(CHIPS)) rack(.network(boards[k*TRAYS*BOARDS+:TRAYS*BOARDS]));
        end
        if(TRAYS==1 && BOARDS==2) begin:p12
            rt_riscv_hall_compute_rack_12 #(.CHIPS(CHIPS)) rack(.network(boards[k*TRAYS*BOARDS+:TRAYS*BOARDS]));
        end
        if(TRAYS==2 && BOARDS==1) begin:p21
            rt_riscv_hall_compute_rack_21 #(.CHIPS(CHIPS)) rack(.network(boards[k*TRAYS*BOARDS+:TRAYS*BOARDS]));
        end
        if(TRAYS==2 && BOARDS==2) begin:p22
            rt_riscv_hall_compute_rack_22 #(.CHIPS(CHIPS)) rack(.network(boards[k*TRAYS*BOARDS+:TRAYS*BOARDS]));
        end
    end
    for(l=0;l<LEAVES;l=l+1) begin:leaves
        rt_riscv_hall_leaf_rack rack(.network(leaf_ports[l*36+:36]));
        for(s=0;s<SPINES;s=s+1) begin:uplink_exports
            assign uplinks[l*SPINES+s]=leaf_ports[l*36+32+s];
        end
    end
    for(q=0;q<8*TRAYS*BOARDS;q=q+1) begin:attachments
        rt_riscv_demo_cable #(.LENGTH_MM(20000)) cable(.a(boards[q]),.b(leaf_ports[(q%LEAVES)*36+q/LEAVES]));
    end
endmodule
// Separate physical hall-end row containing only authored spine racks.
(* rt_spec="configured.riscv-hall.row.v1" *)
module rt_riscv_hall_network_row #(parameter SPINES=2)(inout wire [SPINES*16-1:0] network);
    genvar s;
    for(s=0;s<SPINES;s=s+1) begin:spines
        rt_riscv_hall_spine_rack rack(.network(network[s*16+:16]));
    end
endmodule
// One hall of ROWS compute rows plus a separate spine row; no physical timing assertion.
(* rt_spec="configured.riscv-hall.hall.v1" *)
module rt_riscv_hall #(parameter ROWS=4,LEAVES=2,SPINES=2,TRAYS=2,BOARDS=2,CHIPS=2);
    wire [ROWS*LEAVES*SPINES-1:0] uplinks;
    wire [SPINES*16-1:0] spine_ports;
    rt_riscv_hall_network_row #(.SPINES(SPINES)) network_row(.network(spine_ports));
    genvar r,l,s;
    for(r=0;r<ROWS;r=r+1) begin:rows
        rt_riscv_hall_compute_row #(.LEAVES(LEAVES),.SPINES(SPINES),.TRAYS(TRAYS),.BOARDS(BOARDS),.CHIPS(CHIPS)) row(.uplinks(uplinks[r*LEAVES*SPINES+:LEAVES*SPINES]));
        for(l=0;l<LEAVES;l=l+1) begin:leaves
            for(s=0;s<SPINES;s=s+1) begin:spines
                rt_riscv_demo_cable #(.LENGTH_MM(20000)) cable(.a(uplinks[(r*LEAVES+l)*SPINES+s]),.b(spine_ports[s*16+r*LEAVES+l]));
            end
        end
    end
endmodule
// Authored integer population admission, with every board using its fixed 128-core chips.
(* rt_spec="configured.riscv-hall.datacenter.v1" *)
module rt_riscv_hall_datacenter #(parameter ROWS=4,LEAVES=2,SPINES=2,TRAYS=2,BOARDS=2,CHIPS=2);
    if(ROWS<2 || ROWS>4 || (LEAVES!=1 && LEAVES!=2 && LEAVES!=4) || (SPINES!=1 && SPINES!=2 && SPINES!=4) || TRAYS<1 || TRAYS>2 || BOARDS<1 || BOARDS>2 || CHIPS<1 || CHIPS>2) begin:invalid
        rt_error_riscv_hall_population_out_of_range fail();
    end
    rt_riscv_hall #(.ROWS(ROWS),.LEAVES(LEAVES),.SPINES(SPINES),.TRAYS(TRAYS),.BOARDS(BOARDS),.CHIPS(CHIPS)) hall();
endmodule
