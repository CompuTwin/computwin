pub mod cable_paths;
pub mod cable_routing;
pub mod device_role;
pub mod layout;
pub mod packed;
pub mod packed_soa;
pub mod surface_geometry;
#[cfg(test)]
extern crate self as fabric_viewer_core;
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
pub(crate) mod test_native;
