# Embedded hall runtime inputs

`mesh128-contract.json` is a byte-for-byte packaged copy of the canonical
`specifications/riscv/mesh128-contract.json`. The hall execution profile pins
its SHA-256; the CLI checks that digest and the contract's source revision and
shape before using its facts. Update the canonical specification, profile and
packaged copy together when deliberately versioning the runtime contract.

`hall_execution_profile.json` is the packaged profile. Its `roles` state, per
role (board, chip, core, bank, links, bridge, ...), the specification id, the
component kind and the parent role; `hall_devices` do the same for the hall's
compute and switch devices. The CLI's target validators read these roles and
name no specification id, so another design fills the roles with its own
parts by editing the profile. The Life workload links
to this canonical file, and its staging process copies the profile into the
standalone runtime. Source attestation binds the link target without relying
on platform-dependent symlink permission bits.
