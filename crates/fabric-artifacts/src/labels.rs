//! RT-ARCH-757: short stable cable labels and endpoint rack locations.
//!
//! A label code is the Crockford base32 text of a domain-separated SHA-256
//! over the subject kind and identity, cut to at least [`MIN_CODE_CHARS`]
//! characters. Only codes whose prefix collides with another subject's are
//! extended, one character at a time, so a printed label changes only when a
//! new subject collides with it. With 10 characters about 0.0004 collisions
//! are expected at 1,000,384 cables.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result};
use fabric_model::MaterializedView;
use sha2::{Digest, Sha256};

/// Domain separator of the label code hash.
const LABEL_CODE_DOMAIN: &[u8] = b"computwin.cable-labels.v1";
/// Crockford base32 alphabet (no I, L, O or U).
const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Minimum code length.
pub(crate) const MIN_CODE_CHARS: usize = 10;
/// Maximum printed label length, suffix included.
pub(crate) const MAX_LABEL_CHARS: usize = 16;

/// Kind of labeled subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LabelSubject {
    Cable,
    Assembly,
}

impl LabelSubject {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Cable => "cable",
            Self::Assembly => "cable_assembly",
        }
    }
}

/// Full Crockford base32 text of the subject's label hash (52 characters).
fn full_code(kind: LabelSubject, id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(LABEL_CODE_DOMAIN);
    hasher.update([0]);
    hasher.update(kind.as_str().as_bytes());
    hasher.update([0]);
    hasher.update((id.len() as u64).to_be_bytes());
    hasher.update(id.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(52);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for byte in digest {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(CROCKFORD[((buffer >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(CROCKFORD[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// Unique label codes for every subject: at least `min_chars` characters,
/// extended only where prefixes collide.
pub(crate) fn cable_label_codes(
    subjects: &[(LabelSubject, &str)],
    min_chars: usize,
) -> Result<BTreeMap<(LabelSubject, String), String>> {
    let mut full = BTreeMap::new();
    for (kind, id) in subjects {
        if full
            .insert((*kind, (*id).to_owned()), full_code(*kind, id))
            .is_some()
        {
            anyhow::bail!(
                "cable label subject {} '{}' is listed twice",
                kind.as_str(),
                id
            );
        }
    }
    let mut lengths: BTreeMap<&(LabelSubject, String), usize> =
        full.keys().map(|key| (key, min_chars.max(1))).collect();
    loop {
        let mut by_prefix = BTreeMap::<&str, Vec<&(LabelSubject, String)>>::new();
        for (key, length) in &lengths {
            let code = &full[*key];
            by_prefix
                .entry(&code[..(*length).min(code.len())])
                .or_default()
                .push(key);
        }
        let colliding: BTreeSet<&(LabelSubject, String)> = by_prefix
            .values()
            .filter(|keys| keys.len() > 1)
            .flatten()
            .copied()
            .collect();
        if colliding.is_empty() {
            break;
        }
        for key in colliding {
            let length = lengths.get_mut(key).expect("known subject");
            anyhow::ensure!(
                *length < full[key].len(),
                "cable label subjects collide on their whole hash"
            );
            *length += 1;
        }
    }
    Ok(lengths
        .into_iter()
        .map(|(key, length)| (key.clone(), full[key][..length].to_owned()))
        .collect())
}

/// The label codes of a stream of subjects that is never held (RT-ARCH-1030): the codes equal
/// [`cable_label_codes`], and the memory is one sort run plus the subjects whose prefixes collide.
///
/// Every subject's code prefix of `min_chars` characters is spilled to an external sort. Two
/// subjects can only collide at a longer length when their prefixes of `min_chars` are equal, so a
/// group of equal prefixes is extended by [`cable_label_codes`] alone, and a subject outside every
/// group keeps its prefix.
pub(crate) struct StreamedLabelCodes {
    min_chars: usize,
    extended: BTreeMap<(LabelSubject, String), String>,
}

impl StreamedLabelCodes {
    pub(crate) fn build(
        subjects: impl IntoIterator<Item = Result<(LabelSubject, String)>>,
        min_chars: usize,
        spill_parent: &std::path::Path,
        run_bytes: usize,
    ) -> Result<Self> {
        Self::build_from(
            |add| {
                for subject in subjects {
                    let (kind, id) = subject?;
                    add(kind, &id)?;
                }
                Ok(())
            },
            min_chars,
            spill_parent,
            run_bytes,
        )
    }

    pub(crate) fn build_from(
        visit: impl FnOnce(&mut dyn FnMut(LabelSubject, &str) -> Result<()>) -> Result<()>,
        min_chars: usize,
        spill_parent: &std::path::Path,
        run_bytes: usize,
    ) -> Result<Self> {
        let min_chars = min_chars.max(1);
        let mut sorter = crate::spill::ExternalSorter::new_in(spill_parent, run_bytes)?;
        visit(&mut |kind, id| {
            let code = full_code(kind, id);
            let mut record = code[..min_chars].as_bytes().to_vec();
            record.push(0);
            record.push(match kind {
                LabelSubject::Cable => 0,
                LabelSubject::Assembly => 1,
            });
            record.extend_from_slice(id.as_bytes());
            sorter.push(record)
        })?;
        let mut extended = BTreeMap::new();
        let mut group: Vec<(LabelSubject, String)> = Vec::new();
        let mut group_prefix: Vec<u8> = Vec::new();
        let mut close = |group: &mut Vec<(LabelSubject, String)>| -> Result<()> {
            if group.len() > 1 {
                let subjects: Vec<(LabelSubject, &str)> = group
                    .iter()
                    .map(|(kind, id)| (*kind, id.as_str()))
                    .collect();
                extended.extend(cable_label_codes(&subjects, min_chars)?);
            }
            group.clear();
            Ok(())
        };
        for record in sorter.finish()? {
            let record = record?;
            let split = record
                .iter()
                .position(|byte| *byte == 0)
                .context("a spilled label record is malformed")?;
            let (prefix, rest) = (&record[..split], &record[split + 1..]);
            if prefix != group_prefix.as_slice() {
                close(&mut group)?;
                group_prefix = prefix.to_vec();
            }
            let id =
                String::from_utf8(rest[1..].to_vec()).context("a label subject is not text")?;
            let kind = if rest[0] == 0 {
                LabelSubject::Cable
            } else {
                LabelSubject::Assembly
            };
            group.push((kind, id));
        }
        close(&mut group)?;
        Ok(Self {
            min_chars,
            extended,
        })
    }

    /// The code of a subject the stream held.
    pub(crate) fn code(&self, kind: LabelSubject, id: &str) -> String {
        match self.extended.get(&(kind, id.to_owned())) {
            Some(code) => code.clone(),
            None => full_code(kind, id)[..self.min_chars].to_owned(),
        }
    }
}

/// One printed label: the code plus its end suffix, at most
/// [`MAX_LABEL_CHARS`] characters.
pub(crate) fn label(code: &str, suffix: &str) -> Result<String> {
    let label = format!("{code}-{suffix}");
    anyhow::ensure!(
        label.len() <= MAX_LABEL_CHARS,
        "cable label '{label}' exceeds {MAX_LABEL_CHARS} characters"
    );
    Ok(label)
}

/// Rack and U of a device or panel. The U is printed only from an exact
/// rack placement, never guessed; without one the rack comes from the
/// device's or panel's own rack and the U is empty.
pub(crate) fn endpoint_location(view: &MaterializedView, endpoint: &str) -> (String, String) {
    if let Some(placement) = view.device_rack_placements.get(endpoint) {
        return (placement.rack_path.clone(), placement.start_u.to_string());
    }
    let rack = view
        .devices
        .iter()
        .find(|device| device.path == endpoint)
        .and_then(|device| device.rack_id.clone())
        .or_else(|| {
            view.panels
                .iter()
                .find(|panel| panel.id == endpoint)
                .map(|panel| panel.rack_id.clone())
        })
        .unwrap_or_default();
    (rack, String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cable_label_codes_match_stable_vectors() {
        // Computed independently with python3 hashlib: SHA-256 over
        // b"computwin.cable-labels.v1" 0x00 kind 0x00, the u64 big-endian id
        // length and the id; Crockford base32; first 10 characters.
        let subjects = [
            (LabelSubject::Cable, "CAB-ROW-1"),
            (LabelSubject::Cable, "dc.a->dc.b"),
            (LabelSubject::Assembly, "cartridge0"),
        ];
        let codes = cable_label_codes(&subjects, MIN_CODE_CHARS).unwrap();
        let get = |kind, id: &str| codes[&(kind, id.to_owned())].as_str();
        assert_eq!(get(LabelSubject::Cable, "CAB-ROW-1"), "X07A9H8CYF");
        assert_eq!(get(LabelSubject::Cable, "dc.a->dc.b"), "3PBS617DXC");
        assert_eq!(get(LabelSubject::Assembly, "cartridge0"), "X74W0ES3ZW");
    }

    #[test]
    fn cable_label_codes_extend_only_colliding_codes() {
        let ids: Vec<String> = (0..40).map(|index| format!("cable-{index}")).collect();
        let subjects: Vec<_> = ids
            .iter()
            .map(|id| (LabelSubject::Cable, id.as_str()))
            .collect();
        let codes = cable_label_codes(&subjects, 1).unwrap();
        let unique: BTreeSet<&String> = codes.values().collect();
        assert_eq!(unique.len(), ids.len(), "codes are unique");
        let mut first = BTreeMap::<char, usize>::new();
        for id in &ids {
            let c = full_code(LabelSubject::Cable, id).chars().next().unwrap();
            *first.entry(c).or_default() += 1;
        }
        for id in &ids {
            let full = full_code(LabelSubject::Cable, id);
            let code = &codes[&(LabelSubject::Cable, id.clone())];
            assert!(full.starts_with(code.as_str()));
            if first[&full.chars().next().unwrap()] == 1 {
                assert_eq!(code.len(), 1, "{id}: a unique prefix keeps its code");
            } else {
                assert!(code.len() > 1, "{id}: a colliding prefix extends");
            }
        }
        // Negative control: 40 one-character codes over 32 symbols collide.
        let truncated: BTreeSet<char> = ids
            .iter()
            .map(|id| full_code(LabelSubject::Cable, id).chars().next().unwrap())
            .collect();
        assert!(truncated.len() < ids.len());
    }

    #[test]
    fn streamed_codes_equal_the_listed_codes_with_collisions_and_many_runs() {
        let ids: Vec<String> = (0..300).map(|index| format!("cable-{index}")).collect();
        let mut subjects: Vec<(LabelSubject, &str)> = ids
            .iter()
            .map(|id| (LabelSubject::Cable, id.as_str()))
            .collect();
        subjects.push((LabelSubject::Assembly, "cartridge0"));
        for min_chars in [1, 2, MIN_CODE_CHARS] {
            let listed = cable_label_codes(&subjects, min_chars).unwrap();
            let streamed = StreamedLabelCodes::build(
                subjects
                    .iter()
                    .map(|(kind, id)| Ok((*kind, id.to_string()))),
                min_chars,
                &std::env::temp_dir(),
                64,
            )
            .unwrap();
            for (kind, id) in &subjects {
                assert_eq!(
                    streamed.code(*kind, id),
                    listed[&(*kind, id.to_string())],
                    "{id} at {min_chars}"
                );
            }
        }
        let twice = StreamedLabelCodes::build(
            [
                Ok((LabelSubject::Cable, "a".to_owned())),
                Ok((LabelSubject::Cable, "a".to_owned())),
            ],
            MIN_CODE_CHARS,
            &std::env::temp_dir(),
            64,
        );
        assert!(twice.is_err(), "a subject listed twice is refused");
    }

    #[test]
    fn labels_longer_than_the_limit_fail() {
        assert_eq!(label("ABCDEFGHJK", "A").unwrap(), "ABCDEFGHJK-A");
        assert!(label("ABCDEFGHJKMNPQ", "12").is_err());
    }

    #[test]
    fn borrowed_label_subjects_spill_while_their_source_is_running() {
        let dir = tempfile::tempdir().unwrap();
        let subjects = [
            (LabelSubject::Cable, "CAB-ROW-1"),
            (LabelSubject::Assembly, "cartridge0"),
            (LabelSubject::Cable, "dc.a->dc.b"),
        ];
        let codes = StreamedLabelCodes::build_from(
            |add| {
                for (kind, path) in subjects {
                    add(kind, path)?;
                    assert!(
                        std::fs::read_dir(dir.path())?.any(|entry| {
                            entry.is_ok_and(|entry| entry.path().join("run-0").is_file())
                        }),
                        "the exporter must spill before its cable path walk completes"
                    );
                }
                Ok(())
            },
            1,
            dir.path(),
            1,
        )
        .unwrap();
        let expected = cable_label_codes(&subjects, 1).unwrap();
        for (kind, id) in subjects {
            assert_eq!(codes.code(kind, id), expected[&(kind, id.to_owned())]);
        }
        assert!(codes.code(LabelSubject::Assembly, "cartridge0").len() > 1);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        let failed = StreamedLabelCodes::build_from(
            |add| {
                add(LabelSubject::Cable, "rack/link")?;
                anyhow::bail!("a cable path is unreadable")
            },
            1,
            dir.path(),
            1,
        );
        assert_eq!(
            failed.err().unwrap().to_string(),
            "a cable path is unreadable"
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
