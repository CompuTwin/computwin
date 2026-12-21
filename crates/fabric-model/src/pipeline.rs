//! Pipeline boundary envelopes.
//!
//! `Unverified<T>` is intentionally not a trust witness. It is a public carrier
//! for an IR value plus provenance, so untrusted transforms and ingest adapters can
//! hand results to the trusted validation layer without depending on trust wrappers.

/// Where an unverified pipeline value came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provenance {
    /// Name of the producing adapter or transform.
    pub producer: String,
    /// Optional source identifier such as a file path, provider object, or pass name.
    pub source: Option<String>,
}

impl Provenance {
    /// Create provenance for a producer with no additional source identifier.
    pub fn new(producer: impl Into<String>) -> Self {
        Self {
            producer: producer.into(),
            source: None,
        }
    }

    /// Create provenance for a producer and source identifier.
    pub fn with_source(producer: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            producer: producer.into(),
            source: Some(source.into()),
        }
    }
}

/// Public untrusted value envelope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unverified<T> {
    inner: T,
    provenance: Provenance,
}

impl<T> Unverified<T> {
    /// Wrap an untrusted pipeline value with provenance.
    pub fn new(inner: T, provenance: Provenance) -> Self {
        Self { inner, provenance }
    }

    /// Borrow the contained value.
    pub fn get(&self) -> &T {
        &self.inner
    }

    /// Borrow the provenance.
    pub fn provenance(&self) -> &Provenance {
        &self.provenance
    }

    /// Consume the envelope and return the contained value.
    pub fn into_inner(self) -> T {
        self.inner
    }

    /// Consume the envelope and return both value and provenance.
    pub fn into_parts(self) -> (T, Provenance) {
        (self.inner, self.provenance)
    }
}
