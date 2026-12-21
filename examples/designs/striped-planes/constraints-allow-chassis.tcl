# The chassis is a declared shared failure domain: the planes may share it (and the switch trays
# inside it) without a finding.
set_property RT_CONTRACT_ALLOW_SHARED [get_cells shared/chassis] [get_contracts striped]
