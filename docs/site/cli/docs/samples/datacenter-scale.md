# Scaling a native design

Prove a small project first. Keep reusable topology composition in Verilog
modules, with explicit parameters and supported bounds. Keep device facts in
JSON specifications and placement requirements in Tcl.

The rack-to-chip example is bounded: `rt_computer_rack` accepts one through eight
servers and a GPU-server count between zero and the server count. Its checked-in
constraint script selects all eight baseline servers. Reducing the module
population also requires updating constraints that select removed instances.
Do not scale a project by changing a parameter while leaving incompatible
selectors, port widths or physical requirements behind.

Validate, build and inspect each new configuration before moving to larger
populations. Review actual inventory, external cable counts and warnings.
Reachability alone does not prove rack capacity, cable reach or vendor conformance.

The [quickstart](../learning/getting-started.md) supplies small baselines.
Run small default checks before large datacenter examples or ignored XL tests;
record memory, runtime, tool versions and unresolved physical facts for a large run.
