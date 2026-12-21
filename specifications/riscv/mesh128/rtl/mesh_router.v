// Two independent instances per node: requests and responses.
// Single-flit packets: {destination[7:0], source[7:0], byte_addr[14:0], strb[3:0], data[31:0]}.
module mesh_router #(parameter X=0,Y=0,NX=16, W=67)(
 input wire clk,resetn,
 input wire [4:0] in_valid, output wire [4:0] in_ready,
 input wire [5*W-1:0] in_data,
 output reg [4:0] out_valid,input wire [4:0] out_ready,
 output reg [5*W-1:0] out_data
);
 // Ports: 0 local, 1 west, 2 east, 3 north, 4 south.
 reg [4:0] full;
 reg [W-1:0] slot[0:4];
 reg [2:0] rr[0:4];
 reg [4:0] pop;
 reg [4:0] locked;
 reg [2:0] held[0:4];
 reg [2:0] grant[0:4];
 integer o,k,i,candidate,dest,dx,dy;
 integer route[0:4];
 assign in_ready=~full & {5{resetn}};
 always @* begin
  for(i=0;i<5;i=i+1) begin
   dest=slot[i][66:59]; dx=dest%NX;dy=dest/NX;
   if(dx<X)route[i]=1;else if(dx>X)route[i]=2;
   else if(dy<Y)route[i]=3;else if(dy>Y)route[i]=4;else route[i]=0;
  end
  out_valid=0;out_data=0;pop=0;
  for(o=0;o<5;o=o+1) begin
   grant[o]=0;
   if(locked[o])begin
    grant[o]=held[o];out_valid[o]=full[held[o]];
   end
   for(k=0;k<5;k=k+1) begin
    candidate=rr[o]+k;if(candidate>=5)candidate=candidate-5;
    if(!out_valid[o] && full[candidate] && route[candidate]==o)begin
     out_valid[o]=1;grant[o]=candidate;
    end
   end
   if(out_valid[o])out_data[o*W+:W]=slot[grant[o]];
   if(out_valid[o] && out_ready[o])pop[grant[o]]=1;
  end
 end
 integer n;
 always @(posedge clk)begin
  if(!resetn)begin
   full<=0;locked<=0;
   for(n=0;n<5;n=n+1)begin rr[n]<=0;slot[n]<=0;held[n]<=0;end
  end else begin
   for(n=0;n<5;n=n+1)begin
    if(out_valid[n]&&!out_ready[n])begin locked[n]<=1;held[n]<=grant[n];end
    if(out_valid[n]&&out_ready[n])locked[n]<=0;
    if(pop[n])full[n]<=0;
    if(in_valid[n] && in_ready[n])begin full[n]<=1;slot[n]<=in_data[n*W+:W];end
    if(out_valid[n] && out_ready[n])rr[n]<=grant[n]==4?0:grant[n]+1;
   end
  end
 end
endmodule
