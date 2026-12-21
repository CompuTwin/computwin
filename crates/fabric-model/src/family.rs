//! Fabric topology family discriminator.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FabricFamily {
    Clos,
    #[serde(rename = "infiniband")]
    InfiniBand,
    Dragonfly,
    Torus,
    Hypercube,
}
