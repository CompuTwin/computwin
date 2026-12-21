// Negative original: contradictory panel height and absent NIC rail assignment.
// The private test configuration supplies corrections; product loading never does.
module design;
 parameter PANEL_COMPONENT_HEIGHT_U=1;
 parameter PANEL_SLOT_HEIGHT_U=3;
 parameter NIC_TO_PLANE_DEFINED=0;
 if(PANEL_COMPONENT_HEIGHT_U != PANEL_SLOT_HEIGHT_U) begin:invalid_height
  rt_error_meta_dsf_panel_slot_height_mismatch fail();
 end else if(!NIC_TO_PLANE_DEFINED) begin:missing_mapping
  rt_error_meta_dsf_missing_nic_to_plane fail();
 end
 rt_meta_dsf_structural_datacenter DC();
endmodule
(* rt_spec="configured.meta_dsf.datacenter.v1" *)
module rt_meta_dsf_structural_datacenter;
 rt_meta_dsf_hall #(.PATCH_PANEL(1)) HALL();
endmodule
