// Pick one compute population. Cabinet order is a model index, not a host ID.
// SYSTEM: 0 Frontier, 1 Aurora, 2 El Capitan, 3 Alps GH200.
// FULL=0 keeps one cabinet for interactive queries. FULL=1 is a cluster job.
module design #(parameter SYSTEM=3, FULL=0);
    if (SYSTEM<0 || SYSTEM>3 || (FULL!=0 && FULL!=1)) begin: invalid
        rt_error_select_one_cray_ex_population_and_size bad();
    end
    ex_site #(.SYSTEM(SYSTEM), .FULL(FULL)) site();
endmodule

(* rt_spec="ex.site.v1" *)
module ex_site #(parameter SYSTEM=3, FULL=0);
    localparam COUNT=SYSTEM==0 ? 77 : SYSTEM==1 ? 166 : 90;
    genvar r, c;
    generate
        // CSCS publishes a row layout for the GH200 portion of Alps.
        for (r=0; r<(SYSTEM==3 ? (FULL ? 4 : 1) : 0); r=r+1) begin: rows
            ex_gh200_row #(.FULL(FULL)) row();
        end
        for (c=0; c<(SYSTEM==3 ? 0 : (FULL ? COUNT : 1)); c=c+1) begin: cabinets
            ex_cabinet #(.SYSTEM(SYSTEM)) rack();
        end
    endgenerate
endmodule

(* rt_spec="ex.alps.row.v1" *)
module ex_gh200_row #(parameter FULL=0);
    genvar c;
    for (c=0; c<(FULL ? 6 : 1); c=c+1) begin: cabinets
        ex_cabinet #(.SYSTEM(3)) rack();
    end
endmodule

(* rt_spec="ex.cabinet.v1" *)
module ex_cabinet #(parameter SYSTEM=3);
    genvar i;
    for (i=0; i<8; i=i+1) begin: chassis
        if (SYSTEM==0) begin: frontier
            ex_frontier_chassis enclosure();
        end
        if (SYSTEM==1) begin: aurora
            ex_aurora_chassis enclosure();
        end
        if (SYSTEM==2) begin: el_capitan
            ex_el_capitan_chassis enclosure();
        end
        if (SYSTEM==3) begin: alps
            ex_alps_chassis enclosure();
        end
    end
endmodule

// Each tray preserves a chassis in the typed ancestry of its devices.
// Blade indices enumerate populated positions. No external cabling is asserted.
(* rt_spec="ex.frontier.chassis.v1" *)
module ex_frontier_chassis;
    genvar b, n;
    for (b=0; b<8; b=b+1) begin: blades
        for (n=0; n<2; n=n+1) begin: positions
            rt_frontier_node node();
        end
    end
endmodule

(* rt_spec="ex.aurora.chassis.v1" *)
module ex_aurora_chassis;
    genvar b;
    for (b=0; b<8; b=b+1) begin: blades
        rt_aurora_node node();
    end
endmodule

(* rt_spec="ex.elcapitan.chassis.v1" *)
module ex_el_capitan_chassis;
    genvar b, n;
    for (b=0; b<8; b=b+1) begin: blades
        for (n=0; n<2; n=n+1) begin: positions
            rt_el_capitan_node node();
        end
    end
    ex_rabbit rabbit();
endmodule

(* rt_spec="ex.alps.chassis.v1" *)
module ex_alps_chassis;
    genvar b, n;
    for (b=0; b<7; b=b+1) begin: blades
        for (n=0; n<2; n=n+1) begin: boards
            rt_alps_node node();
        end
    end
endmodule

// Storage belongs to a shared service node, once per 16 compute nodes.
(* rt_spec="ex.rabbit.v1" *)
module ex_rabbit;
    ex_rabbit_cpu processor();
    genvar i;
    for (i=0; i<16; i=i+1) begin: drives
        ex_rabbit_nvme ssd();
    end
    ex_rabbit_spare spare0(), spare1();
endmodule

(* blackbox, rt_spec="ex.rabbit.cpu.v1" *) module ex_rabbit_cpu; endmodule
(* blackbox, rt_spec="ex.rabbit.nvme.v1" *) module ex_rabbit_nvme; endmodule
(* blackbox, rt_spec="ex.rabbit.spare.v1" *) module ex_rabbit_spare; endmodule
