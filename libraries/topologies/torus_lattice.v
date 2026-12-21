// Cable-independent N-dimensional torus/mesh pin pairing (one to six dimensions).
// Node index is mixed radix with dimension 0 varying fastest. Each node supplies
// 2*DIMS attachments ordered d0+, d0-, d1+, d1-, ... Link (node, d) mates the
// node's d+ attachment (a) with the d- attachment (b) of its successor in
// dimension d. WRAP bit d closes dimension d into a ring; a cleared bit leaves
// an open mesh edge. Extent-two wrapped dimensions use two links on distinct
// attachments. Links are grouped by dimension, then ordered by node within a
// dimension; the caller instantiates its own selected cable between a[i] and
// b[i] for every i. Unused dimensions must have extent 1.
//
// Only module-level parameters appear inside the generate loops: per-iteration
// localparams make the pinned elaborator superlinear at full machine scale.
module rt_torus_lattice_ports #(
    parameter DIMS=0, D0=1, D1=1, D2=1, D3=1, D4=1, D5=1, WRAP=0
)(
    inout wire [((DIMS>=1 && DIMS<=6) ? D0*D1*D2*D3*D4*D5*2*DIMS : 1)-1:0] ports,
    inout wire [((DIMS>=1 && DIMS<=6) ?
        ((DIMS>0) ? D0*D1*D2*D3*D4*D5/D0*(((WRAP>>0)&1) ? D0 : D0-1) : 0) +
        ((DIMS>1) ? D0*D1*D2*D3*D4*D5/D1*(((WRAP>>1)&1) ? D1 : D1-1) : 0) +
        ((DIMS>2) ? D0*D1*D2*D3*D4*D5/D2*(((WRAP>>2)&1) ? D2 : D2-1) : 0) +
        ((DIMS>3) ? D0*D1*D2*D3*D4*D5/D3*(((WRAP>>3)&1) ? D3 : D3-1) : 0) +
        ((DIMS>4) ? D0*D1*D2*D3*D4*D5/D4*(((WRAP>>4)&1) ? D4 : D4-1) : 0) +
        ((DIMS>5) ? D0*D1*D2*D3*D4*D5/D5*(((WRAP>>5)&1) ? D5 : D5-1) : 0)
        : 1)-1:0] a, b
);
    localparam NODES=D0*D1*D2*D3*D4*D5;
    localparam PORTS=2*DIMS;
    // Strides, links per ring (K), links per dimension (L) and first link (F).
    localparam S0=1, S1=D0, S2=D0*D1, S3=D0*D1*D2, S4=D0*D1*D2*D3, S5=D0*D1*D2*D3*D4;
    localparam K0=((WRAP>>0)&1) ? D0 : D0-1, K1=((WRAP>>1)&1) ? D1 : D1-1;
    localparam K2=((WRAP>>2)&1) ? D2 : D2-1, K3=((WRAP>>3)&1) ? D3 : D3-1;
    localparam K4=((WRAP>>4)&1) ? D4 : D4-1, K5=((WRAP>>5)&1) ? D5 : D5-1;
    localparam L0=(DIMS>0) ? NODES/D0*K0 : 0, L1=(DIMS>1) ? NODES/D1*K1 : 0;
    localparam L2=(DIMS>2) ? NODES/D2*K2 : 0, L3=(DIMS>3) ? NODES/D3*K3 : 0;
    localparam L4=(DIMS>4) ? NODES/D4*K4 : 0;
    localparam F0=0, F1=L0, F2=L0+L1, F3=L0+L1+L2, F4=L0+L1+L2+L3, F5=L0+L1+L2+L3+L4;
    // Used dimensions need extent >= 2; unused dimensions must stay extent 1.
    localparam VALID=(DIMS>=1 && DIMS<=6 && WRAP>=0 && WRAP<(1<<DIMS) &&
        D0>=2 && (DIMS>1 ? D1>=2 : D1==1) && (DIMS>2 ? D2>=2 : D2==1) &&
        (DIMS>3 ? D3>=2 : D3==1) && (DIMS>4 ? D4>=2 : D4==1) && (DIMS>5 ? D5>=2 : D5==1));
    genvar n;
    generate
        if (!VALID) begin : invalid
            rt_error_invalid_torus_lattice_dimensions fail();
        end else begin : valid
            if (DIMS>0) begin : d0
                for (n=0; n<NODES; n=n+1) begin : nodes
                    if ((n/S0)%D0<K0) begin : link
                        assign a[F0+(n/(S0*D0))*(S0*K0)+((n/S0)%D0)*S0+n%S0]=ports[n*PORTS+0];
                        assign b[F0+(n/(S0*D0))*(S0*K0)+((n/S0)%D0)*S0+n%S0]=
                            ports[(((n/S0)%D0+1<D0) ? n+S0 : n-(D0-1)*S0)*PORTS+1];
                    end
                end
            end
            if (DIMS>1) begin : d1
                for (n=0; n<NODES; n=n+1) begin : nodes
                    if ((n/S1)%D1<K1) begin : link
                        assign a[F1+(n/(S1*D1))*(S1*K1)+((n/S1)%D1)*S1+n%S1]=ports[n*PORTS+2];
                        assign b[F1+(n/(S1*D1))*(S1*K1)+((n/S1)%D1)*S1+n%S1]=
                            ports[(((n/S1)%D1+1<D1) ? n+S1 : n-(D1-1)*S1)*PORTS+3];
                    end
                end
            end
            if (DIMS>2) begin : d2
                for (n=0; n<NODES; n=n+1) begin : nodes
                    if ((n/S2)%D2<K2) begin : link
                        assign a[F2+(n/(S2*D2))*(S2*K2)+((n/S2)%D2)*S2+n%S2]=ports[n*PORTS+4];
                        assign b[F2+(n/(S2*D2))*(S2*K2)+((n/S2)%D2)*S2+n%S2]=
                            ports[(((n/S2)%D2+1<D2) ? n+S2 : n-(D2-1)*S2)*PORTS+5];
                    end
                end
            end
            if (DIMS>3) begin : d3
                for (n=0; n<NODES; n=n+1) begin : nodes
                    if ((n/S3)%D3<K3) begin : link
                        assign a[F3+(n/(S3*D3))*(S3*K3)+((n/S3)%D3)*S3+n%S3]=ports[n*PORTS+6];
                        assign b[F3+(n/(S3*D3))*(S3*K3)+((n/S3)%D3)*S3+n%S3]=
                            ports[(((n/S3)%D3+1<D3) ? n+S3 : n-(D3-1)*S3)*PORTS+7];
                    end
                end
            end
            if (DIMS>4) begin : d4
                for (n=0; n<NODES; n=n+1) begin : nodes
                    if ((n/S4)%D4<K4) begin : link
                        assign a[F4+(n/(S4*D4))*(S4*K4)+((n/S4)%D4)*S4+n%S4]=ports[n*PORTS+8];
                        assign b[F4+(n/(S4*D4))*(S4*K4)+((n/S4)%D4)*S4+n%S4]=
                            ports[(((n/S4)%D4+1<D4) ? n+S4 : n-(D4-1)*S4)*PORTS+9];
                    end
                end
            end
            if (DIMS>5) begin : d5
                for (n=0; n<NODES; n=n+1) begin : nodes
                    if ((n/S5)%D5<K5) begin : link
                        assign a[F5+(n/(S5*D5))*(S5*K5)+((n/S5)%D5)*S5+n%S5]=ports[n*PORTS+10];
                        assign b[F5+(n/(S5*D5))*(S5*K5)+((n/S5)%D5)*S5+n%S5]=
                            ports[(((n/S5)%D5+1<D5) ? n+S5 : n-(D5-1)*S5)*PORTS+11];
                    end
                end
            end
        end
    endgenerate
endmodule
