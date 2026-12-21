// RT-ARCH-970: two leaves and two spines of ONE switch specification (rt_leaf16); the tier of the
// spines is set by constraints.tcl, so the specification is used at two tiers.
module design;
    wire [15:0] l0, l1, s0, s1;
    rt_leaf16 leaf0(.p(l0));
    rt_leaf16 leaf1(.p(l1));
    rt_leaf16 spine0(.p(s0));
    rt_leaf16 spine1(.p(s1));
    rt_fiber #(.LENGTH_MM(8000)) up00(.a(l0[0]),.b(s0[0]));
    rt_fiber #(.LENGTH_MM(8000)) up01(.a(l0[1]),.b(s1[0]));
    rt_fiber #(.LENGTH_MM(8000)) up10(.a(l1[0]),.b(s0[1]));
    rt_fiber #(.LENGTH_MM(8000)) up11(.a(l1[1]),.b(s1[1]));
endmodule
