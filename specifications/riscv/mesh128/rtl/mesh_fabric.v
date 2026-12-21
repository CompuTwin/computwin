module mesh_fabric #(parameter NX=16,NY=16,N=NX*NY,W=67)(
 input wire clk,resetn,
 input wire [N-1:0] inject_valid,output wire [N-1:0] inject_ready,
 input wire [N*W-1:0] inject_data,
 output wire [N-1:0] eject_valid,input wire [N-1:0] eject_ready,
 output wire [N*W-1:0] eject_data
);
 wire [4:0] iv[0:N-1],ir[0:N-1],ov[0:N-1],orr[0:N-1];
 wire [5*W-1:0] id[0:N-1],od[0:N-1];
 genvar n;
 generate for(n=0;n<N;n=n+1)begin: routers
  assign iv[n][0]=inject_valid[n];assign inject_ready[n]=ir[n][0];
  assign id[n][0+:W]=inject_data[n*W+:W];
  assign eject_valid[n]=ov[n][0];assign orr[n][0]=eject_ready[n];
  assign eject_data[n*W+:W]=od[n][0+:W];
  if(n%NX>0)begin
   assign iv[n][1]=ov[n-1][2];assign id[n][W+:W]=od[n-1][2*W+:W];assign orr[n][1]=ir[n-1][2];
  end else begin assign iv[n][1]=0;assign id[n][W+:W]=0;assign orr[n][1]=0;end
  if(n%NX<NX-1)begin
   assign iv[n][2]=ov[n+1][1];assign id[n][2*W+:W]=od[n+1][W+:W];assign orr[n][2]=ir[n+1][1];
  end else begin assign iv[n][2]=0;assign id[n][2*W+:W]=0;assign orr[n][2]=0;end
  if(n>=NX)begin
   assign iv[n][3]=ov[n-NX][4];assign id[n][3*W+:W]=od[n-NX][4*W+:W];assign orr[n][3]=ir[n-NX][4];
  end else begin assign iv[n][3]=0;assign id[n][3*W+:W]=0;assign orr[n][3]=0;end
  if(n<N-NX)begin
   assign iv[n][4]=ov[n+NX][3];assign id[n][4*W+:W]=od[n+NX][3*W+:W];assign orr[n][4]=ir[n+NX][3];
  end else begin assign iv[n][4]=0;assign id[n][4*W+:W]=0;assign orr[n][4]=0;end
  mesh_router #(.X(n%NX),.Y(n/NX),.NX(NX)) router(
   .clk(clk),.resetn(resetn),.in_valid(iv[n]),.in_ready(ir[n]),.in_data(id[n]),
   .out_valid(ov[n]),.out_ready(orr[n]),.out_data(od[n]));
 end endgenerate
endmodule
