// Configured onboarding models. No vendor product or unprovided geometry is implied.

// Black-box leaf cell bound to spec `configured.onboarding.one.computer.v1`. Ports:
// inout [0:0] p.
(* blackbox, rt_spec="configured.onboarding.one.computer.v1" *)
module rt_onboarding_one_computer(inout wire [0:0] p); endmodule

// Black-box leaf cell bound to spec `configured.onboarding.one.leaf.v1`. Ports:
// inout [15:0] p.
(* blackbox, rt_spec="configured.onboarding.one.leaf.v1" *)
module rt_onboarding_one_leaf(inout wire [15:0] p); endmodule

// Black-box leaf cell bound to spec `configured.onboarding.one.spine.v1`. Ports:
// inout [15:0] p.
(* blackbox, rt_spec="configured.onboarding.one.spine.v1" *)
module rt_onboarding_one_spine(inout wire [15:0] p); endmodule

// Composition bound to spec `configured.onboarding.one.compute_rack.v1` instantiating
// rt_onboarding_one_computer. Ports: inout [3:0] p.
(* rt_spec="configured.onboarding.one.compute_rack.v1" *)
module rt_onboarding_one_compute_rack(inout wire [3:0] p);
    genvar n; generate for(n=0;n<4;n=n+1) begin:nodes rt_onboarding_one_computer node(.p(p[n*1+:1])); end endgenerate
endmodule

// Composition bound to spec `configured.onboarding.one.leaf_rack.v1` instantiating
// rt_onboarding_one_leaf. Ports: inout [15:0] p.
(* rt_spec="configured.onboarding.one.leaf_rack.v1" *)
module rt_onboarding_one_leaf_rack(inout wire [15:0] p);
    rt_onboarding_one_leaf leaf(.p(p));
endmodule

// Composition bound to spec `configured.onboarding.one.spine_rack.v1` instantiating
// rt_onboarding_one_spine. Ports: inout [15:0] p.
(* rt_spec="configured.onboarding.one.spine_rack.v1" *)
module rt_onboarding_one_spine_rack(inout wire [15:0] p);
    rt_onboarding_one_spine spine(.p(p));
endmodule

// Black-box leaf cell bound to spec `configured.onboarding.one.fiber.v1`. Ports:
// inout a; inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.onboarding.one.fiber.v1" *)
module rt_onboarding_one_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule

// Composition bound to spec `configured.onboarding.one.row.v1` instantiating
// rt_onboarding_one_compute_rack, rt_onboarding_one_fiber, rt_onboarding_one_leaf_rack.
// Ports: inout [3:0] up.
(* rt_spec="configured.onboarding.one.row.v1" *)
module rt_onboarding_one_row(inout wire [3:0] up);
    wire [3:0] endpoints;
    wire [15:0] leaves;
    genvar r,p,c;
    generate
        for(r=0;r<1;r=r+1) begin:racks
            rt_onboarding_one_compute_rack rack(.p(endpoints[r*4+:4]));
        end
        for(p=0;p<1;p=p+1) begin:planes
            rt_onboarding_one_leaf_rack rack(.p(leaves[p*16+:16]));
            assign up[p*4+:4]=leaves[p*16+8+:4];
            for(c=0;c<4;c=c+1) begin:computers
                rt_onboarding_one_fiber #(.LENGTH_MM(2000)) cable(.a(endpoints[c*1+p]),.b(leaves[p*16+c]));
            end
        end
    endgenerate
endmodule
// Composition bound to spec `configured.onboarding.one.row.v1` instantiating
// rt_onboarding_one_spine_rack. Ports: inout [15:0] p.
(* rt_spec="configured.onboarding.one.row.v1" *)
module rt_onboarding_one_spine_row(inout wire [15:0] p);
    rt_onboarding_one_spine_rack rack(.p(p));
endmodule

// Composition bound to spec `configured.onboarding.one.datacenter.v1` instantiating
// rt_onboarding_one_hall. Ports: none. Parameters: ROWS=2.
(* rt_spec="configured.onboarding.one.datacenter.v1" *)
module rt_onboarding_one_datacenter #(parameter ROWS=2); rt_onboarding_one_hall #(.ROWS(ROWS)) HALL(); endmodule
// Composition bound to spec `configured.onboarding.one.hall.v1` instantiating
// rt_onboarding_one_fiber, rt_onboarding_one_row, rt_onboarding_one_spine_row. Ports:
// none. Parameters: ROWS=2. Invalid parameters elaborate
// rt_error_onboarding_rows_must_be_one_or_two.
(* rt_spec="configured.onboarding.one.hall.v1" *)
module rt_onboarding_one_hall #(parameter ROWS=2);
    if(ROWS<1 || ROWS>2) begin:invalid_population
        rt_error_onboarding_rows_must_be_one_or_two fail();
    end
    wire [ROWS*4-1:0] up;
    wire [15:0] spines;
    genvar r,p,k;
    generate
        for(r=0;r<ROWS;r=r+1) begin:rows
            rt_onboarding_one_row row(.up(up[r*4+:4]));
        end
        for(p=0;p<1;p=p+1) begin:planes
            rt_onboarding_one_spine_row row(.p(spines[p*16+:16]));
            for(r=0;r<ROWS;r=r+1) begin:rows
                for(k=0;k<4;k=k+1) begin:ports
                    rt_onboarding_one_fiber #(.LENGTH_MM(8000)) cable(.a(up[(r*1+p)*4+k]),.b(spines[p*16+r*4+k]));
                end
            end
        end
    endgenerate
endmodule

// Black-box leaf cell bound to spec `configured.onboarding.four.computer.v1`. Ports:
// inout [3:0] p.
(* blackbox, rt_spec="configured.onboarding.four.computer.v1" *)
module rt_onboarding_four_computer(inout wire [3:0] p); endmodule

// Black-box leaf cell bound to spec `configured.onboarding.four.leaf.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.onboarding.four.leaf.v1" *)
module rt_onboarding_four_leaf(inout wire [31:0] p); endmodule

// Black-box leaf cell bound to spec `configured.onboarding.four.spine.v1`. Ports:
// inout [31:0] p.
(* blackbox, rt_spec="configured.onboarding.four.spine.v1" *)
module rt_onboarding_four_spine(inout wire [31:0] p); endmodule

// Composition bound to spec `configured.onboarding.four.compute_rack.v1` instantiating
// rt_onboarding_four_computer. Ports: inout [15:0] p.
(* rt_spec="configured.onboarding.four.compute_rack.v1" *)
module rt_onboarding_four_compute_rack(inout wire [15:0] p);
    genvar n; generate for(n=0;n<4;n=n+1) begin:nodes rt_onboarding_four_computer node(.p(p[n*4+:4])); end endgenerate
endmodule

// Composition bound to spec `configured.onboarding.four.leaf_rack.v1` instantiating
// rt_onboarding_four_leaf. Ports: inout [31:0] p.
(* rt_spec="configured.onboarding.four.leaf_rack.v1" *)
module rt_onboarding_four_leaf_rack(inout wire [31:0] p);
    rt_onboarding_four_leaf leaf(.p(p));
endmodule

// Composition bound to spec `configured.onboarding.four.spine_rack.v1` instantiating
// rt_onboarding_four_spine. Ports: inout [31:0] p.
(* rt_spec="configured.onboarding.four.spine_rack.v1" *)
module rt_onboarding_four_spine_rack(inout wire [31:0] p);
    rt_onboarding_four_spine spine(.p(p));
endmodule

// Black-box leaf cell bound to spec `configured.onboarding.four.fiber.v1`. Ports:
// inout a; inout b. Parameters: LENGTH_MM=0.
(* blackbox, rt_spec="configured.onboarding.four.fiber.v1" *)
module rt_onboarding_four_fiber #(parameter LENGTH_MM=0)(inout wire a,b); endmodule

// Composition bound to spec `configured.onboarding.four.row.v1` instantiating
// rt_onboarding_four_compute_rack, rt_onboarding_four_fiber,
// rt_onboarding_four_leaf_plane. Ports: inout [31:0] up.
(* rt_spec="configured.onboarding.four.row.v1" *)
module rt_onboarding_four_row(inout wire [31:0] up);
    wire [31:0] endpoints;
    wire [127:0] leaves;
    genvar r,p,c;
    generate
        for(r=0;r<2;r=r+1) begin:racks
            rt_onboarding_four_compute_rack rack(.p(endpoints[r*16+:16]));
        end
        for(p=0;p<4;p=p+1) begin:planes
            rt_onboarding_four_leaf_plane #(.PLANE_ORDINAL(p)) plane(.p(leaves[p*32+:32]));
            assign up[p*8+:8]=leaves[p*32+16+:8];
            for(c=0;c<8;c=c+1) begin:computers
                rt_onboarding_four_fiber #(.LENGTH_MM(3000)) cable(.a(endpoints[c*4+p]),.b(leaves[p*32+c]));
            end
        end
    endgenerate
endmodule
// Composition bound to spec `configured.onboarding.four.row.v1` instantiating
// rt_onboarding_four_spine_rack. Ports: inout [31:0] p.
(* rt_spec="configured.onboarding.four.row.v1" *)
module rt_onboarding_four_spine_row(inout wire [31:0] p);
    rt_onboarding_four_spine_rack rack(.p(p));
endmodule

// Composition bound to spec `configured.onboarding.four.plane.v1` instantiating
// rt_onboarding_four_leaf_rack. Ports: inout [31:0] p. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.onboarding.four.plane.v1" *)
module rt_onboarding_four_leaf_plane #(parameter PLANE_ORDINAL=-1)(inout wire [31:0] p); rt_onboarding_four_leaf_rack rack(.p(p)); endmodule
// Composition bound to spec `configured.onboarding.four.plane.v1` instantiating
// rt_onboarding_four_spine_row. Ports: inout [31:0] p. Parameters: PLANE_ORDINAL=-1.
(* rt_spec="configured.onboarding.four.plane.v1" *)
module rt_onboarding_four_spine_plane #(parameter PLANE_ORDINAL=-1)(inout wire [31:0] p); rt_onboarding_four_spine_row row(.p(p)); endmodule

// Composition bound to spec `configured.onboarding.four.datacenter.v1` instantiating
// rt_onboarding_four_hall. Ports: none. Parameters: ROWS=2.
(* rt_spec="configured.onboarding.four.datacenter.v1" *)
module rt_onboarding_four_datacenter #(parameter ROWS=2); rt_onboarding_four_hall #(.ROWS(ROWS)) HALL(); endmodule
// Composition bound to spec `configured.onboarding.four.hall.v1` instantiating
// rt_onboarding_four_fiber, rt_onboarding_four_row, rt_onboarding_four_spine_plane.
// Ports: none. Parameters: ROWS=2. Invalid parameters elaborate
// rt_error_onboarding_rows_must_be_one_or_two.
(* rt_spec="configured.onboarding.four.hall.v1" *)
module rt_onboarding_four_hall #(parameter ROWS=2);
    if(ROWS<1 || ROWS>2) begin:invalid_population
        rt_error_onboarding_rows_must_be_one_or_two fail();
    end
    wire [ROWS*32-1:0] up;
    wire [127:0] spines;
    genvar r,p,k;
    generate
        for(r=0;r<ROWS;r=r+1) begin:rows
            rt_onboarding_four_row row(.up(up[r*32+:32]));
        end
        for(p=0;p<4;p=p+1) begin:planes
            rt_onboarding_four_spine_plane #(.PLANE_ORDINAL(p)) plane(.p(spines[p*32+:32]));
            for(r=0;r<ROWS;r=r+1) begin:rows
                for(k=0;k<8;k=k+1) begin:ports
                    rt_onboarding_four_fiber #(.LENGTH_MM(15000)) cable(.a(up[(r*4+p)*8+k]),.b(spines[p*32+r*8+k]));
                end
            end
        end
    endgenerate
endmodule
