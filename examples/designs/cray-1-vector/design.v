// Full banks with the matching interleave. This is a structural inventory of
// the CRAY-1 computation, memory and I/O sections, not an instruction simulator.
module design #(parameter BANKS=16);
    if (BANKS!=8 && BANKS!=16) begin: invalid
        rt_error_cray1_requires_8_or_16_banks bad();
    end
    cray1_system #(.BANKS(BANKS)) machine();
endmodule

(* rt_spec="cray1.system.v1" *)
module cray1_system #(parameter BANKS=16);
    cray1_computation cpu();
    genvar i;
    for (i=0; i<BANKS; i=i+1) begin: banks
        cray1_bank memory();
    end
    for (i=0; i<12; i=i+1) begin: channels
        cray1_input incoming();
        cray1_output outgoing();
    end
endmodule

// Each chassis holds 64 data bit modules and eight check bit modules.
// Report user capacity on the bank once. Logical indices do not imply slot order.
(* rt_spec="cray1.bank.v1" *)
module cray1_bank;
    genvar i;
    for (i=0; i<64; i=i+1) begin: data
        cray1_data_bit board();
    end
    for (i=0; i<8; i=i+1) begin: check
        cray1_check_bit board();
    end
endmodule

(* rt_spec="cray1.computation.v1" *)
module cray1_computation;
    cray1_address_unit address_add(), address_multiply();
    cray1_scalar_unit scalar_add(), scalar_shift(), scalar_logical(), scalar_pop_leading();
    cray1_vector_unit vector_add(), vector_shift(), vector_logical();
    cray1_floating_unit fp_add(), fp_multiply(), fp_reciprocal_approximation();

    genvar i;
    for (i=0; i<8; i=i+1) begin: primary
        cray1_a address();
        cray1_s scalar();
        cray1_v vector_reg();
    end
    for (i=0; i<64; i=i+1) begin: intermediate
        cray1_b address();
        cray1_t scalar();
    end
    for (i=0; i<4; i=i+1) begin: instruction
        cray1_buffer parcels();
    end
endmodule

(* blackbox, rt_spec="cray1.data_bit.v1" *) module cray1_data_bit; endmodule
(* blackbox, rt_spec="cray1.check_bit.v1" *) module cray1_check_bit; endmodule
(* blackbox, rt_spec="cray1.address_unit.v1" *) module cray1_address_unit; endmodule
(* blackbox, rt_spec="cray1.scalar_unit.v1" *) module cray1_scalar_unit; endmodule
(* blackbox, rt_spec="cray1.vector_unit.v1" *) module cray1_vector_unit; endmodule
(* blackbox, rt_spec="cray1.floating_unit.v1" *) module cray1_floating_unit; endmodule
(* blackbox, rt_spec="cray1.a.v1" *) module cray1_a; endmodule
(* blackbox, rt_spec="cray1.b.v1" *) module cray1_b; endmodule
(* blackbox, rt_spec="cray1.s.v1" *) module cray1_s; endmodule
(* blackbox, rt_spec="cray1.t.v1" *) module cray1_t; endmodule
(* blackbox, rt_spec="cray1.v.v1" *) module cray1_v; endmodule
(* blackbox, rt_spec="cray1.buffer.v1" *) module cray1_buffer; endmodule
(* blackbox, rt_spec="cray1.input.v1" *) module cray1_input; endmodule
(* blackbox, rt_spec="cray1.output.v1" *) module cray1_output; endmodule
