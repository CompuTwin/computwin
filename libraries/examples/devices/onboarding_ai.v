// Family: devices/onboarding_ai.v
// Supported dimensions: rt_onboarding_ai_datacenter takes GPU_BUDGET and derives
// RACKS = GPU_BUDGET/64. Below 64 it elaborates
// rt_error_ai_budget_below_one_rack, from 64 to 127
// rt_error_ai_population_below_two_hall_four_plane_minimum, and above eight racks
// (GPU_BUDGET/64 > 8) rt_error_ai_required_racks_exceed_eight_slot_facility. The
// racks split across two halls with rows of WIDTH racks.
module rt_example_devices_onboarding_ai;
    rt_onboarding_ai_datacenter #(.GPU_BUDGET(256)) datacenter();
endmodule
