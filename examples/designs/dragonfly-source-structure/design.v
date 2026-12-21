// Structure-original entry point; scope.json declares physical Row groups.
module design #(parameter RACKS_PER_GROUP=4);
 rt_source_df_datacenter #(.RACKS_PER_GROUP(RACKS_PER_GROUP)) DC();
endmodule
