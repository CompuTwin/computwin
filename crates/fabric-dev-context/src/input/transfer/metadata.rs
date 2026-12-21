//! Streaming hashes for the existing canonical capture representation.

use super::*;
use serde::ser::{SerializeMap, SerializeSeq};
use std::io::Write;

/// Shared work ceiling for all membership hashes and the final manifest hash.
pub(super) struct MetadataBudget<'a> {
    remaining: Option<usize>,
    written: usize,
    cancel: &'a Cancellation,
    failure: Option<InputError>,
}

struct HashWriter<'a, 'b> {
    digest: Sha256,
    budget: &'a mut MetadataBudget<'b>,
}

impl Write for HashWriter<'_, '_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let checked = checkpoint(self.budget.cancel).and_then(|()| {
            let written = self
                .budget
                .written
                .checked_add(bytes.len())
                .ok_or_else(|| resource("captured-input metadata byte count overflow"))?;
            let remaining = self
                .budget
                .remaining
                .map(|remaining| {
                    remaining.checked_sub(bytes.len()).ok_or_else(|| {
                        resource("captured-input metadata hashing exceeds byte ceiling")
                    })
                })
                .transpose()?;
            Ok((written, remaining))
        });
        let (written, remaining) = match checked {
            Ok(counts) => counts,
            Err(error) => {
                self.budget.failure = Some(error);
                return Err(io::Error::other("captured-input metadata hashing stopped"));
            }
        };
        self.budget.written = written;
        self.budget.remaining = remaining;
        for chunk in bytes.chunks(64 * 1024) {
            if let Err(error) = checkpoint(self.budget.cancel) {
                self.budget.failure = Some(error);
                return Err(io::Error::other(
                    "captured-input metadata hashing cancelled",
                ));
            }
            self.digest.update(chunk);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MetadataBudget<'a> {
    pub(super) fn new(maximum: Option<usize>, cancel: &'a Cancellation) -> Self {
        Self {
            remaining: maximum,
            written: 0,
            cancel,
            failure: None,
        }
    }

    pub(super) fn hash(&mut self, value: &impl Serialize) -> Result<String, InputError> {
        checkpoint(self.cancel)?;
        let mut writer = HashWriter {
            digest: Sha256::new(),
            budget: self,
        };
        serde_json::to_writer(&mut writer, value).map_err(|_| {
            writer
                .budget
                .failure
                .take()
                .unwrap_or_else(|| malformed("cannot serialize captured-input metadata"))
        })?;
        checkpoint(writer.budget.cancel)?;
        Ok(format!("sha256:{:x}", writer.digest.finalize()))
    }

    pub(super) fn capture_digest(&mut self, capture: &InputCapture) -> Result<String, InputError> {
        self.hash(&Manifest(capture))
    }
}

struct Bindings<'a>(&'a InputCapture);

impl Serialize for Bindings<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.bindings.len()))?;
        for value in self.0.binding_values() {
            seq.serialize_element(&value)?;
        }
        seq.end()
    }
}

struct Records<'a>(&'a InputCapture);

impl Serialize for Records<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.records))?;
        for value in self.0.record_values() {
            seq.serialize_element(&value)?;
        }
        seq.end()
    }
}

struct Manifest<'a>(&'a InputCapture);

impl Serialize for Manifest<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Same sorted keys and shared record values as InputCapture::input_digest,
        // emitted one record at a time rather than constructing the entire DOM.
        let mut map = serializer.serialize_map(Some(3))?;
        map.serialize_entry("bindings", &Bindings(self.0))?;
        map.serialize_entry("capture_version", &1)?;
        map.serialize_entry("records", &Records(self.0))?;
        map.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_ceiling_counts_serialized_bytes_across_hashes() {
        let cancel = Cancellation::default();
        let mut budget = MetadataBudget::new(Some(8), &cancel);
        assert_eq!(budget.hash(&"abc").unwrap(), digest(b"\"abc\""));
        assert_eq!(budget.hash(&"a").unwrap(), digest(b"\"a\""));
        assert_eq!(
            budget.hash(&0).unwrap_err().kind,
            InputErrorKind::ResourceLimit
        );
    }

    #[test]
    fn metadata_hashing_observes_cancellation_during_serialization() {
        struct Cancels<'a>(&'a Cancellation);
        impl Serialize for Cancels<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut seq = serializer.serialize_seq(Some(2))?;
                seq.serialize_element("first")?;
                self.0.cancel();
                seq.serialize_element("second")?;
                seq.end()
            }
        }
        let cancel = Cancellation::default();
        assert_eq!(
            MetadataBudget::new(Some(1024), &cancel)
                .hash(&Cancels(&cancel))
                .unwrap_err()
                .kind,
            InputErrorKind::Cancelled
        );
    }
}
