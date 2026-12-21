// Family: devices/nvl72_greenfield.v
// Supported dimensions: rt_greenfield_hall and _datacenter take RACKS_PER_ROW >= 1
// and ROWS >= 1, otherwise rt_error_greenfield_positive_layout. RACKS =
// ROWS*RACKS_PER_ROW racks give ENDPOINTS = RACKS*36. LEAVES = ceil(ENDPOINTS/64)
// leaves per plane have POSITIONS = ceil(ENDPOINTS/LEAVES) positions, and
// SPINES = ceil(LEAVES*POSITIONS/128) spines serve each of four planes.
module rt_example_devices_nvl72_greenfield;
    rt_greenfield_datacenter #(.RACKS_PER_ROW(2), .ROWS(1)) datacenter();
endmodule
