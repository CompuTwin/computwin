// Eight-computer baseline; SERVER_COUNT supports smaller/larger bounded variants.
(* rt_spec="illustrative.rack42.v1" *)
module rt_illustrative_gpu_rack #(parameter SERVER_COUNT=8, GPU_SERVER_COUNT=4, TOR_PROFILE=0)(inout wire [7:0] uplinks);
    wire [SERVER_COUNT*2-1:0] server_ports;
    wire [31:0] tor_a,tor_b;
    rt_tor32 #(.TOR_PROFILE(TOR_PROFILE)) tor_a_switch(.p(tor_a));
    rt_tor32 #(.TOR_PROFILE(TOR_PROFILE)) tor_b_switch(.p(tor_b));
    assign uplinks={tor_b[11:8],tor_a[11:8]};
    genvar i;
    generate
        if(SERVER_COUNT<1 || SERVER_COUNT>8 || GPU_SERVER_COUNT<0 || GPU_SERVER_COUNT>SERVER_COUNT) begin: invalid
            rt_error_rack_population_out_of_range fail();
        end
        for(i=0;i<SERVER_COUNT;i=i+1) begin: servers
            rt_illustrative_gpu_computer #(.GPU_COUNT(i>=SERVER_COUNT-GPU_SERVER_COUNT ? 2 : 0)) host(.uplink(server_ports[i*2+:2]));
            rt_fiber #(.LENGTH_MM(2000)) nic0_cable(.a(server_ports[i*2]),.b(tor_a[i]));
            rt_fiber #(.LENGTH_MM(2000)) nic1_cable(.a(server_ports[i*2+1]),.b(tor_b[i]));
        end
    endgenerate
endmodule
