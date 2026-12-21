module mesh_node #(parameter ID=0,N=256)(
 input wire clk,resetn,run,clear,
 output wire req_valid,input wire req_ready,output wire [66:0] req_data,
 input wire incoming_valid,output wire incoming_ready,input wire [66:0] incoming_data,
 output reg reply_valid,input wire reply_ready,output reg [66:0] reply_data,
 input wire response_valid,output wire response_ready,input wire [66:0] response_data,
 input wire host_en,input wire [12:0] host_addr,input wire [31:0] host_data,
 input wire [3:0] host_strb,output wire [31:0] host_q,
 output reg [31:0] status,output wire trap,
 output reg [31:0] local_count,remote_count,served_count
);
 wire cv;wire [31:0] ca,cd,cq;wire [3:0] cs;wire cr;
 wire ismem=ca< N*32768;
 wire islocal=ismem && ca[22:15]==ID;
 wire isremote=ismem && !islocal;
 wire isio=ca[31:8]==24'h100000;
 reg pending;
 reg [1:0] state;
 reg last_remote,owner;
 reg [7:0] requester;
 reg local_ready;
 wire choose_remote=incoming_valid && !reply_valid && (!(cv&&islocal) || !last_remote);
 wire service_remote=run && state==0 && choose_remote;
 wire service_local=run && state==0 && cv && islocal && !choose_remote;
 // Ready depends only on local availability, never on incoming valid.
 assign incoming_ready=run && state==0 && !reply_valid && (!(cv&&islocal)||!last_remote);
 assign req_valid=run && cv && isremote && !pending;
 assign req_data={ca[22:15],8'(ID),ca[14:0],cs,cd};
 assign response_ready=run && pending;
 assign cr=islocal?local_ready:isremote?(pending&&response_valid):cv;
 assign cq=islocal?host_q:isremote?response_data[31:0]:
           isio?(ca[7:0]==8'h10 ? ID:ca[7:0]==8'h14 ? N:ca[7:0]==8'h40 ? status:32'hdeadbeef):32'hdeadbeef;
 // Local synchronous CPU reset breaks the platform reset's long path into
 // every CPU control cone. Keep one register per node after synthesis.
 // Memory services remain gated by run, so stopping cannot issue a late write.
 (* DONT_TOUCH = "yes" *) reg cpu_resetn = 1'b0;
 always @(posedge clk) cpu_resetn <= resetn && run;
 picorv32 #(.PROGADDR_RESET(ID*32768),.STACKADDR((ID+1)*32768),
  .ENABLE_MUL(0),.ENABLE_DIV(0),.ENABLE_IRQ(0)) cpu(
  .clk(clk),.resetn(cpu_resetn),.trap(trap),.mem_valid(cv),.mem_instr(),
  .mem_ready(cr),.mem_addr(ca),.mem_wdata(cd),.mem_wstrb(cs),.mem_rdata(cq),
  .pcpi_wr(1'b0),.pcpi_rd(32'b0),.pcpi_wait(1'b0),.pcpi_ready(1'b0),.irq(32'b0));
 (* ram_style="ultra" *)reg [31:0] ram[0:8191];
 reg [31:0] mem_q;
 wire en=host_en||service_local||service_remote;
 wire [12:0] addr=host_en?host_addr:service_remote?incoming_data[50:38]:ca[14:2];
 wire [31:0] data=host_en?host_data:service_remote?incoming_data[31:0]:cd;
 wire [3:0] strb=host_en?host_strb:service_remote?incoming_data[35:32]:cs;
 assign host_q=mem_q;
 integer b;
 always @(posedge clk)if(en)begin
  mem_q<=ram[addr];
  for(b=0;b<4;b=b+1)if(strb[b])ram[addr][b*8+:8]<=data[b*8+:8];
 end
 always @(posedge clk)begin
  local_ready<=0;
  if(!resetn||clear)begin status<=0;local_count<=0;remote_count<=0;served_count<=0;end
  else if(run)begin
   if(service_local)local_count<=local_count+1;
   if(req_valid&&req_ready)remote_count<=remote_count+1;
   if(service_remote)served_count<=served_count+1;
   if(cv&&cr&&isio&&ca[7:0]==8'h40&&|cs)status<=cd;
  end
  if(!resetn||!run||clear)begin
   state<=0;pending<=0;last_remote<=0;owner<=0;requester<=0;
   reply_valid<=0;reply_data<=0;local_ready<=0;
  end else begin
   if(req_valid&&req_ready)pending<=1;
   if(response_valid&&response_ready)pending<=0;
   if(reply_valid&&reply_ready)reply_valid<=0;
   case(state)
   0: if(service_local||service_remote)begin
    owner<=service_remote;last_remote<=service_remote;
    requester<=incoming_data[58:51];state<=1;
   end
   1: begin
    if(owner)begin reply_data<={requester,8'(ID),15'b0,4'b0,mem_q};reply_valid<=1;end
    else local_ready<=1;
    state<=2;
   end
   2:state<=0;
   endcase
  end
 end
endmodule
