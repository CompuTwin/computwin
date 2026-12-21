# The design claims endpoint-level redundancy (RT_CONTRACT_JUDGE_ENDPOINT_LOCAL), so an endpoint's
# own breakout is judged like any element: it carries lanes of every plane, and losing it loses all
# of them for every pair that contains that endpoint, more than the one plane the contract allows.
set_property RT_CONTRACT_MAX_PLANES_LOST 1 [get_contracts striped]
set_property RT_CONTRACT_JUDGE_ENDPOINT_LOCAL true [get_contracts striped]
