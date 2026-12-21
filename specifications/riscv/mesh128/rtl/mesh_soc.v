module mesh_soc #(parameter NX=16,NY=16,N=NX*NY)(
 input wire clk,resetn,
 input wire h_valid,h_write,input wire [15:0] h_addr,input wire [31:0] h_wdata,
 input wire [3:0] h_wstrb,output reg h_ready,output reg [31:0] h_rdata,
 output wire done_irq
);
 reg running,done,clear;
 reg [31:0] cycles,limit,failure;
 reg [7:0] selected;
 reg [1:0] hs;
 wire [N-1:0] reqv,reqr,inv,inr,repv,repr,resv,resr,traps,finished;
 wire [N*67-1:0] reqd,ind,repd,resd;
 wire [31:0] status[0:N-1],hq[0:N-1],lc[0:N-1],rc[0:N-1],sc[0:N-1];
 wire fire=h_valid&&hs==0;
 wire host_mem=fire&&!running&&h_addr[15]&&selected<N;
 assign done_irq=done;
 mesh_fabric #(.NX(NX),.NY(NY)) requests(.clk(clk),.resetn(resetn&&running&&!clear),
  .inject_valid(reqv),.inject_ready(reqr),.inject_data(reqd),
  .eject_valid(inv),.eject_ready(inr),.eject_data(ind));
 mesh_fabric #(.NX(NX),.NY(NY)) responses(.clk(clk),.resetn(resetn&&running&&!clear),
  .inject_valid(repv),.inject_ready(repr),.inject_data(repd),
  .eject_valid(resv),.eject_ready(resr),.eject_data(resd));
 genvar n;
 generate for(n=0;n<N;n=n+1)begin:nodes
  assign finished[n]=status[n]!=0;
  mesh_node #(.ID(n),.N(N)) node(.clk(clk),.resetn(resetn),.run(running&&!clear),.clear(clear),
   .req_valid(reqv[n]),.req_ready(reqr[n]),.req_data(reqd[n*67+:67]),
   .incoming_valid(inv[n]),.incoming_ready(inr[n]),.incoming_data(ind[n*67+:67]),
   .reply_valid(repv[n]),.reply_ready(repr[n]),.reply_data(repd[n*67+:67]),
   .response_valid(resv[n]),.response_ready(resr[n]),.response_data(resd[n*67+:67]),
   .host_en(host_mem&&selected==n),.host_addr(h_addr[14:2]),.host_data(h_wdata),
   .host_strb(h_write?h_wstrb:4'b0),.host_q(hq[n]),.status(status[n]),.trap(traps[n]),
   .local_count(lc[n]),.remote_count(rc[n]),.served_count(sc[n]));
 end endgenerate
 always @(posedge clk)begin
  h_ready<=0;clear<=0;
  if(!resetn)begin
   running<=0;done<=0;cycles<=0;limit<=10000000;failure<=0;selected<=0;hs<=0;h_rdata<=0;clear<=1;
  end else begin
   if(running&&!clear)begin
    cycles<=cycles+1;
    if(|traps)begin running<=0;done<=1;failure<=1;end
    else if(cycles>=limit)begin running<=0;done<=1;failure<=3;end
    else if(&finished)begin running<=0;done<=1;end
   end
   case(hs)
   0:if(h_valid)begin
    if(h_addr[15])begin hs<=1;end
    else begin
     h_ready<=1;hs<=2;
     case(h_addr)
      0:h_rdata<={28'b0,!running,!running,done,running};
      4:h_rdata<=32'h4d455348;
      8:h_rdata<=N;
      12:h_rdata<={16'(NY),16'(NX)};
      16:h_rdata<=selected;
      28:h_rdata<=cycles;
      40:h_rdata<=limit;
      44:h_rdata<=failure;
      64:h_rdata<=selected<N?status[selected]:32'hdeadbeef;
      68:h_rdata<=selected<N?lc[selected]:0;
      72:h_rdata<=selected<N?rc[selected]:0;
      76:h_rdata<=selected<N?sc[selected]:0;
      default:h_rdata<=32'hdeadbeef;
     endcase
     if(!h_write&&h_addr==0&&done)done<=0;
     if(h_write&&h_wstrb[0])begin
      if(h_addr==16&&!running)selected<=h_wdata[7:0];
      if(h_addr==40&&!running&&(&h_wstrb))limit<=h_wdata;
      if(h_addr==0&&h_wdata[0]&&!running)begin running<=1;done<=0;clear<=1;cycles<=0;failure<=0;end
      if(h_addr==48&&h_wdata[0])begin running<=0;done<=0;failure<=0;end
     end
    end
   end
   1:begin h_rdata<=!running&&selected<N?hq[selected]:32'hdeadbeef;h_ready<=1;hs<=2;end
   2:if(!h_valid)hs<=0;
   endcase
  end
 end
endmodule
