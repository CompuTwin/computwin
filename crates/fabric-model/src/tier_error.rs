use thiserror::Error;

#[derive(Debug, Error)]
pub enum TierError {
    #[error("parse error: {0}")]
    Parse(String),

    #[error("template not found: {0}")]
    TemplateNotFound(String),

    #[error("panel template not found: {0}")]
    PanelTemplateNotFound(String),

    #[error("invalid wiring pattern: {0}")]
    InvalidWiring(String),

    #[error("parameter not found: {0}")]
    ParamNotFound(String),

    #[error("duplicate name in scope: {0}")]
    DuplicateName(String),

    #[error("glob match error: {0}")]
    GlobMatch(String),

    #[error("port exhausted on device: {0}")]
    PortExhausted(String),

    #[error("panel port exhausted on panel: {0}")]
    PanelPortExhausted(String),

    #[error("connection error: {0}")]
    Connection(String),

    #[error("expansion error: {0}")]
    Expansion(String),

    #[error("cut-sheet error: {0}")]
    CutSheet(String),

    /// A cut-sheet device with no exact classification (RT-ARCH-771). Callers
    /// that accept device metadata name their option for it.
    #[error("cut-sheet error: device '{0}' has no exact classification from device metadata, a unique device_rule, or authored panel port roles")]
    UnclassifiedDevice(String),

    #[error("invalid intent spec: {0}")]
    InvalidIntent(String),

    /// RT-ARCH-338: an authored tier mate-key callback that the family's
    /// lowering would never apply. Rejected instead of silently dropped.
    #[error(
        "unsupported tier callback: fabric.tiers[{index}] '{tier}' {field} \"{function}\" \
         is not applied by {family} lowering; tier mate-key callbacks are honored only \
         for clos and infiniband"
    )]
    UnsupportedTierCallback {
        index: usize,
        tier: String,
        /// `src_mate_key_fn` or `dst_mate_key_fn`.
        field: &'static str,
        function: String,
        /// Serialized family name, for example `dragonfly`.
        family: &'static str,
    },

    #[error("invalid NVLink template: {0}")]
    InvalidNvLink(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("yaml error: {0}")]
    Yaml(String),
}

pub type Result<T> = std::result::Result<T, TierError>;
