// Grouped Dragonfly with patch-panel endpoint trunks, parameterized by the
// original group count, routers per group, links per group pair and endpoint
// population. Each group owns its local router mesh; a per-group global bank
// maps (peer group, link) to router ports, so identical groups elaborate once.

// Pure constant permutation of one router's endpoint attachments onto its
// panel slots. Attachment j is group entry SWITCH+j*SWITCHES. Slots follow the
// authored rack identity order (decimal text: rack 10 sorts before rack 2),
// then entry ordinal. No runtime string parsing or engine naming inference.
module rt_dragonfly_panel_slots #(
    parameter ENTRIES=0, SWITCHES=1, SWITCH=0, ENTRIES_PER_RACK=1
)(inout wire [(SWITCH<ENTRIES ? (ENTRIES-SWITCH+SWITCHES-1)/SWITCHES : 1)-1:0] logical,physical);
    localparam COUNT=SWITCH<ENTRIES ? (ENTRIES-SWITCH+SWITCHES-1)/SWITCHES : 0;
    function integer decimal_before;
        input integer a,b;
        integer pa,pb,da,db,done;
        begin
            pa=1; pb=1; done=0; decimal_before=0;
            while(a/pa>=10) pa=pa*10;
            while(b/pb>=10) pb=pb*10;
            while(!done) begin
                da=(a/pa)%10; db=(b/pb)%10;
                if(da!=db) begin decimal_before=(da<db); done=1; end
                else if(pa==1 || pb==1) begin decimal_before=(pa==1 && pb!=1); done=1; end
                else begin pa=pa/10; pb=pb/10; end
            end
        end
    endfunction
    function integer slot;
        input integer attachment;
        integer other,rack,other_rack;
        begin
            slot=0;
            rack=(SWITCH+attachment*SWITCHES)/ENTRIES_PER_RACK;
            for(other=0;other<COUNT;other=other+1) begin
                other_rack=(SWITCH+other*SWITCHES)/ENTRIES_PER_RACK;
                if(decimal_before(other_rack,rack) || (other_rack==rack && other<attachment))
                    slot=slot+1;
            end
        end
    endfunction
    genvar j;
    generate
        if(COUNT<1 || ENTRIES_PER_RACK<1) begin:invalid
            rt_error_dragonfly_panel_slots_without_attachments fail();
        end else begin:valid
            for(j=0;j<COUNT;j=j+1) begin:positions
                assign logical[j]=physical[slot(j)];
            end
        end
    endgenerate
endmodule


// Global-link port ordering shared by the bank and the hall. Pair (g,p) uses
// routers ((g+p)*LINKS+l)%ROUTERS for l<LINKS; a router's global ports are
// filled in ascending peer order. With LINKS dividing ROUTERS, pair (g,p)
// reaches router r exactly when p == (r/LINKS-g) mod (ROUTERS/LINKS), so the
// slot is a closed-form count of earlier peers (no nested search).
module rt_sdf_global_bank #(
    parameter GROUPS=2, ROUTERS=1, LINKS=1, GROUP=0, LOCAL_PORTS=0, PORTS=1
)(inout wire [ROUTERS*PORTS-1:0] ports, inout wire [(GROUPS-1)*LINKS-1:0] bank);
    localparam M=ROUTERS/LINKS;
    function integer residue;
        input integer g,r;
        residue=(r/LINKS+M-g%M)%M;
    endfunction
    function integer slot;
        input integer g,before_peer,r;
        integer c;
        begin
            c=residue(g,r);
            slot=before_peer>c ? (before_peer-1-c)/M+1 : 0;
            if(g<before_peer && g%M==c) slot=slot-1;
        end
    endfunction
    genvar q,l;
    generate
        if(GROUPS<2 || LINKS<1 || ROUTERS%LINKS!=0 || GROUP>=GROUPS) begin:invalid
            rt_error_showcase_dragonfly_global_dimensions fail();
        end else begin:valid
            for(q=0;q<GROUPS-1;q=q+1) begin:peers
                localparam PEER=q<GROUP ? q : q+1;
                for(l=0;l<LINKS;l=l+1) begin:links
                    localparam ROUTER=((GROUP+PEER)*LINKS+l)%ROUTERS;
                    localparam PORT=LOCAL_PORTS+slot(GROUP,PEER,ROUTER);
                    if(PORT>=PORTS) begin:overflow
                        rt_error_showcase_dragonfly_global_capacity fail();
                    end else begin:mapped
                        assign bank[q*LINKS+l]=ports[ROUTER*PORTS+PORT];
                    end
                end
            end
        end
    endgenerate
endmodule

// One group: compute racks (the last may be partial), one rack per router,
// the local all-to-all router mesh (router s port d-1 to router d port s) and a
// three-segment patch/trunk/drop path per endpoint attachment. Attachment e
// (computer-major, NIC-minor) reaches router e%SWITCHES, port ENDPOINT_PORT+e/SWITCHES.
(* rt_spec=SYSTEM==0 ? "configured.showcase.alps.group.v1" : SYSTEM==1 ? "configured.showcase.aurora.group.v1" : SYSTEM==2 ? "configured.showcase.el_capitan.group.v1" : SYSTEM==3 ? "configured.showcase.frontier.group.v1" : "configured.showcase.lumi.group.v1" *)
module rt_sdf_group #(
    parameter SYSTEM=4, NODES=0, NODES_PER_RACK=8, NICS=4, COMPUTE_PANEL=32,
    SWITCHES=1, PORTS=64, SWITCH_PANEL=64, ENDPOINT_PORT=0,
    LOCAL_MM=0, PATCH_MM=0, TRUNK_MM=0, DROP_MM=0
)(inout wire [SWITCHES*PORTS-1:0] network);
    localparam ENTRIES=NODES*NICS;
    localparam ENTRIES_PER_RACK=NODES_PER_RACK*NICS;
    localparam RACKS=(NODES+NODES_PER_RACK-1)/NODES_PER_RACK;
    localparam MAX_ATTACHMENTS=(ENTRIES+SWITCHES-1)/SWITCHES;
    wire [RACKS*COMPUTE_PANEL-1:0] compute_back;
    wire [SWITCHES*SWITCH_PANEL-1:0] switch_back;
    wire [SWITCHES*MAX_ATTACHMENTS-1:0] attachments;
    genvar r,s,d,e;
    generate
        if(NODES<1 || SWITCHES<1 || ENDPOINT_PORT<SWITCHES-1) begin:invalid
            rt_error_showcase_dragonfly_group_population fail();
        end
        for(r=0;r<RACKS;r=r+1) begin:racks
            rt_sdf_compute_rack #(.SYSTEM(SYSTEM),
                .NODES(r<RACKS-1 || NODES%NODES_PER_RACK==0 ? NODES_PER_RACK : NODES%NODES_PER_RACK),
                .NICS(NICS),.PANEL(COMPUTE_PANEL),.PATCH_MM(PATCH_MM)) rack(
                .p(compute_back[r*COMPUTE_PANEL+:COMPUTE_PANEL]));
        end
        for(s=0;s<SWITCHES;s=s+1) begin:switches
            localparam COUNT=s<ENTRIES ? (ENTRIES-s+SWITCHES-1)/SWITCHES : 0;
            rt_sdf_switch_rack #(.SYSTEM(SYSTEM),.PORTS(PORTS),.PANEL(SWITCH_PANEL),
                .ENTRIES(ENTRIES),.SWITCHES(SWITCHES),.SWITCH(s),.ENTRIES_PER_RACK(ENTRIES_PER_RACK),
                .ENDPOINT_PORT(ENDPOINT_PORT),.DROP_MM(DROP_MM)) rack(
                .p(network[s*PORTS+:PORTS]),.back(switch_back[s*SWITCH_PANEL+:SWITCH_PANEL]));
            rt_dragonfly_panel_slots #(.ENTRIES(ENTRIES),.SWITCHES(SWITCHES),.SWITCH(s),
                .ENTRIES_PER_RACK(ENTRIES_PER_RACK)) order(
                .logical(attachments[s*MAX_ATTACHMENTS+:COUNT]),
                .physical(switch_back[s*SWITCH_PANEL+:COUNT]));
            for(d=s+1;d<SWITCHES;d=d+1) begin:local_links
                rt_sdf_fiber #(.SYSTEM(SYSTEM),.LENGTH_MM(LOCAL_MM)) cable(
                    .a(network[s*PORTS+d-1]),.b(network[d*PORTS+s]));
            end
        end
        for(e=0;e<ENTRIES;e=e+1) begin:trunks
            rt_sdf_fiber #(.SYSTEM(SYSTEM),.LENGTH_MM(TRUNK_MM)) cable(
                .a(compute_back[(e/ENTRIES_PER_RACK)*COMPUTE_PANEL+e%ENTRIES_PER_RACK]),
                .b(attachments[(e%SWITCHES)*MAX_ATTACHMENTS+e/SWITCHES]));
        end
    endgenerate
endmodule

// All groups, their global banks and the global cables. Endpoint ports start
// after the local mesh and the largest global window any router uses, exactly
// as the original allocator reserves them. By default the lowest-indexed
// groups get one extra computer each. REMAINDER_TO_LAST=1 puts all remaining
// computers in the final group, as in the published LUMI-G distribution.
(* rt_spec=SYSTEM==0 ? "configured.showcase.alps.hall.v1" : SYSTEM==1 ? "configured.showcase.aurora.hall.v1" : SYSTEM==2 ? "configured.showcase.el_capitan.hall.v1" : SYSTEM==3 ? "configured.showcase.frontier.hall.v1" : "configured.showcase.lumi.hall.v1" *)
module rt_sdf_hall #(
    parameter SYSTEM=4, GROUPS=2, SWITCHES=1, LINKS_PER_PAIR=1, COMPUTERS=0,
    NODES_PER_RACK=8, NICS=4, COMPUTE_PANEL=32, PORTS=64, SWITCH_PANEL=64,
    LOCAL_MM=0, GLOBAL_MM=0, PATCH_MM=0, TRUNK_MM=0, DROP_MM=0, REMAINDER_TO_LAST=0
);
    localparam M=SWITCHES/LINKS_PER_PAIR;
    // Same closed form as rt_sdf_global_bank: router r of group g carries one
    // global link per peer p != g with p == (r/LINKS_PER_PAIR-g) mod M.
    function integer max_global_ports;
        input integer unused;
        integer g,r,c,used;
        begin
            max_global_ports=0;
            for(g=0;g<GROUPS;g=g+1)
                for(r=0;r<SWITCHES;r=r+1) begin
                    c=(r/LINKS_PER_PAIR+M-g%M)%M;
                    used=GROUPS>c ? (GROUPS-1-c)/M+1 : 0;
                    if(g%M==c) used=used-1;
                    if(used>max_global_ports) max_global_ports=used;
                end
        end
    endfunction
    localparam GLOBAL_PORTS=max_global_ports(0);
    localparam ENDPOINT_PORT=SWITCHES-1+GLOBAL_PORTS;
    localparam BANK=(GROUPS-1)*LINKS_PER_PAIR;
    wire [GROUPS*SWITCHES*PORTS-1:0] network;
    wire [GROUPS*BANK-1:0] banks;
    genvar g,s,d,l;
    generate
        if(COMPUTERS<GROUPS || LOCAL_MM<=0 || GLOBAL_MM<=0 || SWITCHES%LINKS_PER_PAIR!=0 ||
                (REMAINDER_TO_LAST!=0 && REMAINDER_TO_LAST!=1)) begin:invalid
            rt_error_showcase_dragonfly_hall_dimensions fail();
        end
        for(g=0;g<GROUPS;g=g+1) begin:groups
            localparam EXTRA=REMAINDER_TO_LAST ? (g==GROUPS-1 ? COMPUTERS%GROUPS : 0)
                : (g<COMPUTERS%GROUPS ? 1 : 0);
            rt_sdf_group #(.SYSTEM(SYSTEM),
                .NODES(COMPUTERS/GROUPS+EXTRA),
                .NODES_PER_RACK(NODES_PER_RACK),.NICS(NICS),.COMPUTE_PANEL(COMPUTE_PANEL),
                .SWITCHES(SWITCHES),.PORTS(PORTS),.SWITCH_PANEL(SWITCH_PANEL),
                .ENDPOINT_PORT(ENDPOINT_PORT),.LOCAL_MM(LOCAL_MM),.PATCH_MM(PATCH_MM),
                .TRUNK_MM(TRUNK_MM),.DROP_MM(DROP_MM)) group(
                .network(network[g*SWITCHES*PORTS+:SWITCHES*PORTS]));
            rt_sdf_global_bank #(.GROUPS(GROUPS),.ROUTERS(SWITCHES),.LINKS(LINKS_PER_PAIR),
                .GROUP(g),.LOCAL_PORTS(SWITCHES-1),.PORTS(PORTS)) global_ports(
                .ports(network[g*SWITCHES*PORTS+:SWITCHES*PORTS]),.bank(banks[g*BANK+:BANK]));
        end
        // Global pairs in lexical (source, destination) order. Peer d sits at
        // bank position d-1 of source s (d>s); s sits at position s of d.
        for(s=0;s<GROUPS;s=s+1) begin:source_groups
            for(d=s+1;d<GROUPS;d=d+1) begin:destination_groups
                for(l=0;l<LINKS_PER_PAIR;l=l+1) begin:links
                    rt_sdf_fiber #(.SYSTEM(SYSTEM),.LENGTH_MM(GLOBAL_MM)) cable(
                        .a(banks[s*BANK+(d-1)*LINKS_PER_PAIR+l]),
                        .b(banks[d*BANK+s*LINKS_PER_PAIR+l]));
                end
            end
        end
    endgenerate
endmodule

// Composition instantiating rt_sdf_hall. Ports: none. Parameters: SYSTEM=4, GROUPS=2,
// SWITCHES=1, LINKS_PER_PAIR=1, COMPUTERS=0, NODES_PER_RACK=8, NICS=4,
// COMPUTE_PANEL=32, PORTS=64, SWITCH_PANEL=64, LOCAL_MM=0, GLOBAL_MM=0, PATCH_MM=0,
// TRUNK_MM=0, DROP_MM=0, REMAINDER_TO_LAST=0.
(* rt_spec=SYSTEM==0 ? "configured.showcase.alps.datacenter.v1" : SYSTEM==1 ? "configured.showcase.aurora.datacenter.v1" : SYSTEM==2 ? "configured.showcase.el_capitan.datacenter.v1" : SYSTEM==3 ? "configured.showcase.frontier.datacenter.v1" : "configured.showcase.lumi.datacenter.v1" *)
module rt_sdf_datacenter #(
    parameter SYSTEM=4, GROUPS=2, SWITCHES=1, LINKS_PER_PAIR=1, COMPUTERS=0,
    NODES_PER_RACK=8, NICS=4, COMPUTE_PANEL=32, PORTS=64, SWITCH_PANEL=64,
    LOCAL_MM=0, GLOBAL_MM=0, PATCH_MM=0, TRUNK_MM=0, DROP_MM=0, REMAINDER_TO_LAST=0
);
    rt_sdf_hall #(.SYSTEM(SYSTEM),.GROUPS(GROUPS),.SWITCHES(SWITCHES),
        .REMAINDER_TO_LAST(REMAINDER_TO_LAST),
        .LINKS_PER_PAIR(LINKS_PER_PAIR),.COMPUTERS(COMPUTERS),.NODES_PER_RACK(NODES_PER_RACK),
        .NICS(NICS),.COMPUTE_PANEL(COMPUTE_PANEL),.PORTS(PORTS),.SWITCH_PANEL(SWITCH_PANEL),
        .LOCAL_MM(LOCAL_MM),.GLOBAL_MM(GLOBAL_MM),.PATCH_MM(PATCH_MM),.TRUNK_MM(TRUNK_MM),
        .DROP_MM(DROP_MM)) HALL();
endmodule
