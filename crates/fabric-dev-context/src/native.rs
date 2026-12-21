//! Native document loading for a development-context resolution attempt.

use crate::input::{InputCapture, InputError, InputRole};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Sealed native input: the physical term model `model.sqlite` with its seal at
/// `trust/model.sqlite.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelKind {
    /// `model.sqlite`.
    Term,
}

impl ModelKind {
    /// The kind of the model file `source`, by its extension.
    pub fn of(source: &Path) -> Result<Self, NativeLoadError> {
        match source.extension().and_then(|value| value.to_str()) {
            Some("sqlite") => Ok(Self::Term),
            _ => Err(NativeLoadError::Unsupported(
                "expected a sealed physical model (model.sqlite)".into(),
            )),
        }
    }

    /// The published model database inside `dir`.
    pub fn model_in(dir: &Path) -> PathBuf {
        dir.join(fabric_engine::model_store::MODEL_FILE)
    }

    /// The seal of the model file `source`, beside it in `trust/`.
    pub fn seal_of(source: &Path) -> Result<PathBuf, NativeLoadError> {
        let Self::Term = Self::of(source)?;
        Ok(source
            .parent()
            .ok_or_else(|| invalid(source, "system model has no parent"))?
            .join(fabric_engine::model_store::SEAL_FILE))
    }
}

/// Loading failures retain input categories independently of native error text.
#[derive(Clone, Debug, thiserror::Error)]
pub enum NativeLoadError {
    /// Allowed-root, resource, cancellation or other captured-input failure.
    #[error(transparent)]
    Input(#[from] InputError),
    /// The persisted document or its integrity companion is invalid.
    #[error("invalid source {path}: {message}")]
    InvalidSource {
        /// Source containing the invalid bytes.
        path: PathBuf,
        /// Native decoder explanation.
        message: String,
    },
    /// A required native capability or configured input format is unsupported.
    #[error("unsupported native input: {0}")]
    Unsupported(String),
}

fn invalid(path: &Path, error: impl std::fmt::Display) -> NativeLoadError {
    NativeLoadError::InvalidSource {
        path: path.to_path_buf(),
        message: error.to_string(),
    }
}

/// Capture the sealed model and its integrity companion, without decoding them.
/// The bytes are the capture's own, so decoding them later (`decode_native`)
/// reads exactly what freshness checks cover.
pub fn read_native(
    source: &Path,
    inputs: &mut InputCapture,
) -> Result<(Arc<[u8]>, Arc<[u8]>), NativeLoadError> {
    let seal_path = ModelKind::seal_of(source)?;
    let bytes = inputs.read_file(source, InputRole::Entry)?;
    let seal = inputs.read_file(&seal_path, InputRole::Helper)?;
    Ok((bytes, seal))
}

/// Open the normalized model for scoped queries over captured, sealed input.
pub fn decode_native(
    source: &Path,
    bytes: &[u8],
    seal: &[u8],
) -> Result<crate::term_machine::TermMachine, NativeLoadError> {
    crate::term_machine::TermMachine::open(source, bytes, seal)
}

/// The seal of a captured term model: its format is admitted and its digest is the captured
/// entry's.
pub(crate) fn term_seal(
    source: &Path,
    entry_sha256_hex: &str,
    seal: &[u8],
) -> Result<fabric_engine::model_store::Seal, NativeLoadError> {
    let seal = fabric_engine::model_store::Seal::from_json(seal)
        .map_err(|error| invalid(source, format!("{error:#}")))?;
    if seal.sha256 != entry_sha256_hex {
        return Err(invalid(source, "system model integrity mismatch"));
    }
    Ok(seal)
}

#[cfg(test)]
mod model_directory_tests {
    use super::*;

    #[test]
    fn model_directory_always_selects_model_sqlite() {
        let dir = tempfile::tempdir().unwrap();
        let normalized = dir.path().join(fabric_engine::model_store::MODEL_FILE);
        assert_eq!(ModelKind::model_in(dir.path()), normalized);
        assert_eq!(ModelKind::of(&normalized).unwrap(), ModelKind::Term);
        assert!(matches!(
            ModelKind::of(&dir.path().join("system-model.json")),
            Err(NativeLoadError::Unsupported(_))
        ));
    }
}
