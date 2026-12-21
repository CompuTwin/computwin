//! RT-ARCH-813 prerequisite: vendor faceplate numbering.
//!
//! A specification names its terminals by zero-based position. A cut sheet names ports by the
//! label printed on, or used by the network operating system for, the faceplate (`Ethernet1/49`,
//! `swp49`, `1/5/2`). This module is the one place that maps between the two. The numbering is
//! authored per group of terminals with its own source, never inferred from a terminal name, a
//! port count or a product family: a terminal outside every group has no faceplate label.
//!
//! A group is either
//!
//! - a template (`label`) with `{n}`, the port number counted from `first`, and, when a port has
//!   several terminals (`lanes_per_port` above 1, a breakout), `{lane}` counted from
//!   `lane_first`; terminals are taken in order, `lanes_per_port` per port; or
//! - an explicit `labels` list, one label per terminal, for faceplates a template cannot say.
//!
//! The terminals of a specification are its configuration, so a group says what one terminal is
//! called in that configuration: a port with two 400G terminals is a breakout whose terminals are
//! its lanes, and the whole-port label names no terminal.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::HardwareFactSource;

/// The two placeholders a template may use.
const PORT_NUMBER: &str = "{n}";
const LANE_NUMBER: &str = "{lane}";

/// One group of terminals with a vendor faceplate naming scheme and its source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceplateNumbering {
    /// Where the vendor states this naming: document, reference and revision.
    pub source: HardwareFactSource,
    /// Terminal ids in faceplate order.
    pub terminals: Vec<String>,
    /// Number of the first port, 0 or 1 as the vendor counts. Required with `label`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<u32>,
    /// Template with `{n}` (and `{lane}` when `lanes_per_port` is above 1). Exclusive with
    /// `labels`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Terminals per port; defaults to 1. Above 1 the terminals are breakout lanes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lanes_per_port: Option<u32>,
    /// Number of the first lane of each port. Required when `lanes_per_port` is above 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane_first: Option<u32>,
    /// Explicit label of every terminal, in `terminals` order. Exclusive with `label`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
}

impl FaceplateNumbering {
    /// The label of every terminal of this group, in `terminals` order, or why the group is
    /// malformed.
    pub fn labels(&self) -> Result<Vec<(String, String)>, String> {
        self.check_source()?;
        if self.terminals.is_empty() {
            return Err("lists no terminals".into());
        }
        if self
            .terminals
            .iter()
            .any(|terminal| terminal.trim().is_empty())
        {
            return Err("names an empty terminal".into());
        }
        let labels = match (&self.label, &self.labels) {
            (Some(_), Some(_)) => {
                return Err("has both label and labels; give exactly one".into());
            }
            (None, None) => return Err("has neither label nor labels; give exactly one".into()),
            (None, Some(labels)) => self.explicit_labels(labels)?,
            (Some(template), None) => self.templated_labels(template)?,
        };
        let mut seen = BTreeSet::new();
        for label in &labels {
            if label.is_empty() || label.trim() != label {
                return Err(format!(
                    "label {label:?} must be nonempty with no surrounding whitespace"
                ));
            }
            if !seen.insert(label.as_str()) {
                return Err(format!(
                    "label {label:?} is given to more than one terminal"
                ));
            }
        }
        let mut terminals = BTreeSet::new();
        for terminal in &self.terminals {
            if !terminals.insert(terminal.as_str()) {
                return Err(format!("lists terminal {terminal} more than once"));
            }
        }
        Ok(self.terminals.iter().cloned().zip(labels).collect())
    }

    fn check_source(&self) -> Result<(), String> {
        let source = &self.source;
        if [&source.title, &source.reference, &source.revision]
            .iter()
            .any(|field| field.trim().is_empty())
        {
            return Err("source needs a title, reference and revision".into());
        }
        Ok(())
    }

    fn explicit_labels(&self, labels: &[String]) -> Result<Vec<String>, String> {
        if self.first.is_some() || self.lanes_per_port.is_some() || self.lane_first.is_some() {
            return Err(
                "labels cannot be combined with first, lanes_per_port or lane_first".into(),
            );
        }
        if labels.len() != self.terminals.len() {
            return Err(format!(
                "lists {} labels for {} terminals; give exactly one label per terminal",
                labels.len(),
                self.terminals.len()
            ));
        }
        Ok(labels.to_vec())
    }

    fn templated_labels(&self, template: &str) -> Result<Vec<String>, String> {
        let lanes = self.lanes_per_port.unwrap_or(1);
        if lanes == 0 {
            return Err("lanes_per_port must be at least 1".into());
        }
        let first = self
            .first
            .ok_or("label needs first (the vendor's first port number)")?;
        let has_n = template.contains(PORT_NUMBER);
        let has_lane = template.contains(LANE_NUMBER);
        let stripped = template.replace(PORT_NUMBER, "").replace(LANE_NUMBER, "");
        if stripped.contains('{') || stripped.contains('}') {
            return Err(format!(
                "label template {template:?} may only use the placeholders {PORT_NUMBER} and {LANE_NUMBER}"
            ));
        }
        if !has_n {
            return Err(format!("label template {template:?} has no {PORT_NUMBER}"));
        }
        if lanes == 1 {
            if has_lane || self.lane_first.is_some() {
                return Err(
                    "{lane} and lane_first need lanes_per_port above 1 (a breakout)".into(),
                );
            }
        } else if !has_lane || self.lane_first.is_none() {
            return Err(format!(
                "lanes_per_port {lanes} needs {LANE_NUMBER} in the label and lane_first"
            ));
        }
        let lanes_usize = usize::try_from(lanes).map_err(|_| "lanes_per_port is too large")?;
        if self.terminals.len() % lanes_usize != 0 {
            return Err(format!(
                "lists {} terminals, which is not a whole number of {lanes}-lane ports",
                self.terminals.len()
            ));
        }
        let lane_first = self.lane_first.unwrap_or(0);
        let number = |start: u32, step: usize| {
            u32::try_from(step)
                .ok()
                .and_then(|step| start.checked_add(step))
                .ok_or_else(|| "port or lane number overflows".to_string())
        };
        (0..self.terminals.len())
            .map(|index| {
                let port = number(first, index / lanes_usize)?;
                let lane = number(lane_first, index % lanes_usize)?;
                Ok(template
                    .replace(PORT_NUMBER, &port.to_string())
                    .replace(LANE_NUMBER, &lane.to_string()))
            })
            .collect()
    }
}

/// Every terminal's label across the groups of one specification, or why they are malformed.
/// A terminal belongs to at most one group and a label names at most one terminal.
pub fn faceplate_labels(groups: &[FaceplateNumbering]) -> Result<Vec<(String, String)>, String> {
    let mut all: Vec<(String, String)> = Vec::new();
    let mut terminals = BTreeSet::new();
    let mut labels = BTreeSet::new();
    for (index, group) in groups.iter().enumerate() {
        let group_labels = group
            .labels()
            .map_err(|error| format!("faceplate_numbering[{index}] {error}"))?;
        for (terminal, label) in group_labels {
            if !terminals.insert(terminal.clone()) {
                return Err(format!(
                    "faceplate_numbering[{index}] terminal {terminal} is numbered by more than one group"
                ));
            }
            if !labels.insert(label.clone()) {
                return Err(format!(
                    "faceplate_numbering[{index}] label {label:?} is given to more than one terminal"
                ));
            }
            all.push((terminal, label));
        }
    }
    Ok(all)
}

/// Why a faceplate label did not resolve to a port.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FaceplateLabelError {
    #[error("device {device} has no faceplate numbering, so the label {label:?} names none of its ports; the specification does not record vendor faceplate numbering")]
    NoNumbering { device: String, label: String },
    #[error("device {device} has no port with the faceplate label {label:?}; the labels are matched exactly")]
    UnknownLabel { device: String, label: String },
}

/// The port of `device_path` whose faceplate label is exactly `label`. `labels` maps a port path
/// (`<device>/<terminal>`) to its label. The match is exact: no case folding, trimming or
/// guessing from the label's shape.
pub fn resolve_faceplate_label(
    labels: &BTreeMap<String, String>,
    device_path: &str,
    label: &str,
) -> Result<String, FaceplateLabelError> {
    let prefix = format!("{device_path}/");
    let own = labels
        .range(prefix.clone()..)
        .take_while(|(path, _)| path.starts_with(&prefix))
        .filter(|(path, _)| !path[prefix.len()..].contains('/'));
    let mut numbered = false;
    for (path, candidate) in own {
        numbered = true;
        if candidate == label {
            return Ok(path.clone());
        }
    }
    Err(if numbered {
        FaceplateLabelError::UnknownLabel {
            device: device_path.to_owned(),
            label: label.to_owned(),
        }
    } else {
        FaceplateLabelError::NoNumbering {
            device: device_path.to_owned(),
            label: label.to_owned(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> HardwareFactSource {
        HardwareFactSource {
            title: "Vendor manual".into(),
            reference: "https://example.invalid/manual.pdf".into(),
            revision: "Rev 1".into(),
        }
    }

    fn terminals(count: usize) -> Vec<String> {
        (0..count).map(|i| format!("p{i}")).collect()
    }

    fn template(count: usize, first: u32, label: &str) -> FaceplateNumbering {
        FaceplateNumbering {
            source: source(),
            terminals: terminals(count),
            first: Some(first),
            label: Some(label.into()),
            lanes_per_port: None,
            lane_first: None,
            labels: None,
        }
    }

    #[test]
    fn a_template_numbers_terminals_from_the_vendors_first_port() {
        let one = template(3, 1, "Ethernet1/{n}").labels().unwrap();
        assert_eq!(
            one,
            vec![
                ("p0".into(), "Ethernet1/1".into()),
                ("p1".into(), "Ethernet1/2".into()),
                ("p2".into(), "Ethernet1/3".into())
            ]
        );
        let zero = template(2, 0, "et-0/0/{n}").labels().unwrap();
        assert_eq!(zero[0].1, "et-0/0/0");
        assert_eq!(zero[1].1, "et-0/0/1");
    }

    #[test]
    fn breakout_lanes_are_numbered_within_their_port() {
        let group = FaceplateNumbering {
            lanes_per_port: Some(2),
            lane_first: Some(0),
            ..template(4, 1, "swp{n}s{lane}")
        };
        let labels: Vec<String> = group.labels().unwrap().into_iter().map(|l| l.1).collect();
        assert_eq!(labels, ["swp1s0", "swp1s1", "swp2s0", "swp2s1"]);
    }

    #[test]
    fn authoring_errors_are_rejected_with_a_reason() {
        let error = |group: FaceplateNumbering| group.labels().unwrap_err();
        assert!(error(template(2, 1, "Ethernet1/1")).contains("no {n}"));
        assert!(error(template(2, 1, "Eth{x}/{n}")).contains("placeholders"));
        assert!(error(template(2, 1, "{n}{lane}")).contains("lanes_per_port above 1"));
        let mut missing_first = template(2, 1, "e{n}");
        missing_first.first = None;
        assert!(error(missing_first).contains("needs first"));
        let lanes_without_lane = FaceplateNumbering {
            lanes_per_port: Some(2),
            ..template(4, 1, "e{n}")
        };
        assert!(error(lanes_without_lane).contains("needs {lane}"));
        let ragged = FaceplateNumbering {
            lanes_per_port: Some(2),
            lane_first: Some(0),
            ..template(3, 1, "e{n}s{lane}")
        };
        assert!(error(ragged).contains("whole number"));
        let mut both = template(2, 1, "e{n}");
        both.labels = Some(vec!["a".into(), "b".into()]);
        assert!(error(both).contains("both label and labels"));
        let overflow = template(2, u32::MAX, "e{n}");
        assert!(error(overflow).contains("overflows"));
        let mut no_source = template(2, 1, "e{n}");
        no_source.source.revision = " ".into();
        assert!(error(no_source).contains("source needs"));
    }

    #[test]
    fn an_explicit_list_must_match_the_terminals_and_have_no_duplicates() {
        let explicit = |labels: &[&str]| FaceplateNumbering {
            source: source(),
            terminals: terminals(3),
            first: None,
            label: None,
            lanes_per_port: None,
            lane_first: None,
            labels: Some(labels.iter().map(|l| l.to_string()).collect()),
        };
        assert_eq!(
            explicit(&["1/1/1", "1/1/2", "mgmt"]).labels().unwrap()[2].1,
            "mgmt"
        );
        assert!(explicit(&["a", "b"])
            .labels()
            .unwrap_err()
            .contains("2 labels for 3"));
        assert!(explicit(&["a", "b", "a"])
            .labels()
            .unwrap_err()
            .contains("more than one"));
        assert!(explicit(&["a", "", "c"])
            .labels()
            .unwrap_err()
            .contains("nonempty"));
        let mut with_first = explicit(&["a", "b", "c"]);
        with_first.first = Some(1);
        assert!(with_first
            .labels()
            .unwrap_err()
            .contains("cannot be combined"));
    }

    #[test]
    fn groups_cannot_share_terminals_or_labels() {
        let a = template(2, 1, "e{n}");
        let overlapping = FaceplateNumbering {
            first: Some(5),
            ..a.clone()
        };
        assert!(faceplate_labels(&[a.clone(), overlapping])
            .unwrap_err()
            .contains("more than one group"));
        let mut other = template(2, 1, "e{n}");
        other.terminals = vec!["q0".into(), "q1".into()];
        assert!(faceplate_labels(&[a, other])
            .unwrap_err()
            .contains("more than one terminal"));
    }

    fn map(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(p, l)| (p.to_string(), l.to_string()))
            .collect()
    }

    #[test]
    fn resolution_is_exact_and_scoped_to_the_device() {
        let labels = map(&[
            ("leaf/p0", "Ethernet1/1"),
            ("leaf/p1", "Ethernet1/2"),
            ("leaf/sub/p0", "Ethernet1/1"),
            ("spine/p0", "Ethernet1/9"),
        ]);
        assert_eq!(
            resolve_faceplate_label(&labels, "leaf", "Ethernet1/2").unwrap(),
            "leaf/p1"
        );
        assert_eq!(
            resolve_faceplate_label(&labels, "leaf", "Ethernet1/1").unwrap(),
            "leaf/p0"
        );
        assert_eq!(
            resolve_faceplate_label(&labels, "leaf", "ethernet1/1"),
            Err(FaceplateLabelError::UnknownLabel {
                device: "leaf".into(),
                label: "ethernet1/1".into()
            })
        );
        assert!(matches!(
            resolve_faceplate_label(&labels, "leaf", "Ethernet1/9"),
            Err(FaceplateLabelError::UnknownLabel { .. })
        ));
        assert!(matches!(
            resolve_faceplate_label(&labels, "host", "Ethernet1/1"),
            Err(FaceplateLabelError::NoNumbering { .. })
        ));
    }
}
