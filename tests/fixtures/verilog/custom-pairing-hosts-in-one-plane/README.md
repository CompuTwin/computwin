# Custom pairing with every host in one plane

Exact original callback wiring assigns both NICs of a computer to its parity plane, so a computer
reaches one plane only. The plane contract requires every pair of computers to be connected in at
least one plane (`RT_CONTRACT_MIN_PLANES 1`); two computers of different parity share no plane, so
the engine rejects the original as `pair_below_min` (connected in 0 of 2 planes)
without weakening that obligation (RT-ARCH-742 slice B closed the coverage gap slice A left when
it removed the destination-rack rule).

`cargo test -p fabric-engine --test integration_7 verilog_custom_wiring::` checks the rejection,
and compares all original relations in a private control that removes only the minimum-planes
clause. This control is diagnostic evidence, not a valid original design. The public
custom-pairing example explicitly corrects per-NIC plane assignment; its independent oracle
expands a separately corrected callback. Hardware facts and cable stock remain unchanged. No
positive-source parity is claimed here.
