//! Exact validator-owned topology locations, independent of rendered messages.
use std::fmt;

/// Location within the topology where a violation occurs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopologyLocation {
    /// Fabric-wide / global scope.
    Global,
    /// Within a specific tier.
    Tier(String),
    /// On a specific device (by path).
    Device(String),
    /// On a specific connection (src_path, dst_path).
    Connection(String, String),
    /// On a specific connector (by id).
    Connector(String),
    /// On a specific mate_key.
    MateKey(String),
}

impl fmt::Display for TopologyLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Global => write!(f, "global"),
            Self::Tier(t) => write!(f, "tier:{t}"),
            Self::Device(d) => write!(f, "device:{d}"),
            Self::Connection(s, d) => write!(f, "connection:{s}->{d}"),
            Self::Connector(c) => write!(f, "connector:{c}"),
            Self::MateKey(k) => write!(f, "mate_key:{k}"),
        }
    }
}
