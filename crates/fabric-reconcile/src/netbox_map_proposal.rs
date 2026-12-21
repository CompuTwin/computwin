//! A reviewable draft of the NetBox identity map,
//! `computwin.netbox-map-proposal/v1`.
//!
//! Mapping thousands of NetBox IDs by hand is the main barrier to NetBox
//! gather. The proposal drafts the map and leaves the decision to a person:
//!
//! - `map` holds exact matches only, already in `computwin.netbox-map/v1`
//!   shape: a NetBox device named exactly like one design device path, and an
//!   interface named exactly like (or as the tail of) one design port path.
//! - `suggestions` holds normalized and inferred matches with their match
//!   kind, confidence and ranked candidates. Nothing in it reaches gather.
//! - `unresolved` holds devices, ports, cables and cable types with no
//!   candidate or that need an authored decision.
//!
//! Device class and tier come only from the desired model. Name tokens only
//! rank candidates; they never set a device kind, and a candidate always
//! reports the class and tier the design gives it. The proposal never builds
//! a plan and gather rejects it by its format identity. A person edits it and
//! saves its `map` object as a `computwin.netbox-map/v1` file.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{bail, Result};
use fabric_model::codec::{decode_json, parse_json_value, DocumentContext};
use serde::{Deserialize, Serialize};

use crate::desired_catalog::DesignCatalog;
use crate::netbox::{Choice, NetBoxSnapshot};
use crate::netbox_map::{
    MapDevice, MapPort, NetBoxMap, EXCLUDABLE_TERMINATION_TYPES, MAPPABLE_TERMINATION_TYPES,
    NETBOX_MAP_FORMAT, NETBOX_MAP_PROPOSAL_FORMAT,
};
use crate::ObservedDeviceType;

const DEVICE_TYPE: &str = "dcim.device";
/// Candidates kept per suggestion.
const MAX_CANDIDATES: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionKind {
    Device,
    Port,
}

/// How a suggestion was found. Exact matches are in `map`, not here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    /// Equal after case, punctuation and whitespace are removed.
    Normalized,
    /// A weaker name or ordinal likeness.
    Inferred,
}

/// One design device or port a NetBox object might be. The class and tier are
/// the design's, never read from a NetBox name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub design_path: String,
    pub match_kind: MatchKind,
    pub confidence: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_type: Option<ObservedDeviceType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suggestion {
    pub kind: SuggestionKind,
    pub object_type: String,
    pub netbox_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub netbox_name: Option<String>,
    /// The match kind and confidence of the best candidate.
    pub match_kind: MatchKind,
    pub confidence: f64,
    /// Best first.
    pub candidates: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unresolved {
    /// `device`, `port`, `cable` or `cable_type`.
    pub kind: String,
    pub object_type: String,
    /// NetBox ID; absent for a cable type, which has a choice value instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub netbox_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub netbox_name: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapProposal {
    pub format: String,
    pub map: NetBoxMap,
    pub suggestions: Vec<Suggestion>,
    pub unresolved: Vec<Unresolved>,
}

impl MapProposal {
    /// Decode a proposal. A map, another version, unknown fields and
    /// duplicate keys are errors.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let context = DocumentContext::new("netbox-map-proposal", "v1");
        let value = parse_json_value(bytes, context)?;
        match value.get("format").and_then(|format| format.as_str()) {
            Some(NETBOX_MAP_PROPOSAL_FORMAT) => {}
            Some(NETBOX_MAP_FORMAT) => bail!(
                "this file is a {NETBOX_MAP_FORMAT} document, not a {NETBOX_MAP_PROPOSAL_FORMAT} proposal"
            ),
            Some(other) => bail!(
                "{}",
                fabric_model::format_id::unsupported_format(
                    "NetBox map proposal",
                    other,
                    NETBOX_MAP_PROPOSAL_FORMAT
                )
            ),
            None => bail!(
                "{}",
                fabric_model::format_id::unsupported_format(
                    "NetBox map proposal",
                    "",
                    NETBOX_MAP_PROPOSAL_FORMAT
                )
            ),
        }
        let proposal: Self = decode_json(bytes, context)?;
        proposal.map.validate()?;
        Ok(proposal)
    }

    pub fn encode(&self) -> Result<String> {
        let mut canonical = self.clone();
        canonical.map = NetBoxMap::decode(canonical.map.encode()?.as_bytes())?;
        let mut json = serde_json::to_string_pretty(&canonical)?;
        json.push('\n');
        Ok(json)
    }
}

/// One cabled NetBox object that needs a design identity.
struct Endpoint<'a> {
    object_type: &'a str,
    id: u64,
    name: &'a str,
    owner: u64,
}

/// Draft an identity map for the cables of `snapshot` against `catalog`.
/// Cables with status `planned` are ignored; they are never gathered.
pub fn propose_map(snapshot: &NetBoxSnapshot, catalog: &dyn DesignCatalog) -> MapProposal {
    let mut unresolved = Vec::new();
    let mut endpoints: BTreeMap<(&str, u64), Endpoint> = BTreeMap::new();
    let mut seen_cable_types = BTreeSet::new();

    let mut cables: Vec<_> = snapshot.cables.iter().collect();
    cables.sort_by_key(|cable| cable.id);
    for cable in cables {
        let cable_id = Some(cable.id);
        let status = cable.status.as_ref().map(Choice::value);
        match status {
            Some("planned") => continue,
            Some("connected") => {}
            Some("decommissioning") => unresolved.push(Unresolved {
                kind: "cable".into(),
                object_type: "dcim.cable".into(),
                netbox_id: cable_id,
                netbox_name: cable.label.clone(),
                reason: "status decommissioning: set `decommissioning_cables` to include or \
                         exclude in the map"
                    .into(),
            }),
            other => {
                unresolved.push(Unresolved {
                    kind: "cable".into(),
                    object_type: "dcim.cable".into(),
                    netbox_id: cable_id,
                    netbox_name: cable.label.clone(),
                    reason: format!("unknown status {other:?}; gather fails closed on it"),
                });
                continue;
            }
        }
        if let Some(choice) = &cable.cable_type {
            seen_cable_types.insert(choice.value().to_string());
        }
        for (side, terminations) in [("A", &cable.a_terminations), ("B", &cable.b_terminations)] {
            if terminations.len() != 1 {
                unresolved.push(Unresolved {
                    kind: "cable".into(),
                    object_type: "dcim.cable".into(),
                    netbox_id: cable_id,
                    netbox_name: cable.label.clone(),
                    reason: format!(
                        "side {side} has {} terminations; a cable needs exactly one per side",
                        terminations.len()
                    ),
                });
                continue;
            }
            let term = &terminations[0];
            if MAPPABLE_TERMINATION_TYPES.contains(&term.object_type.as_str()) {
                if let Some(owner) = term.object.device.as_ref() {
                    endpoints.insert(
                        (term.object_type.as_str(), term.object_id),
                        Endpoint {
                            object_type: term.object_type.as_str(),
                            id: term.object_id,
                            name: term.object.name.as_str(),
                            owner: owner.id,
                        },
                    );
                } else {
                    unresolved.push(Unresolved {
                        kind: "cable".into(),
                        object_type: "dcim.cable".into(),
                        netbox_id: cable_id,
                        netbox_name: cable.label.clone(),
                        reason: format!("side {side} termination has no device owner"),
                    });
                }
            } else {
                let hint = if EXCLUDABLE_TERMINATION_TYPES.contains(&term.object_type.as_str()) {
                    "; add it to `excluded_termination_types` if power or console cables are \
                     meant to be left out"
                } else {
                    ""
                };
                unresolved.push(Unresolved {
                    kind: "cable".into(),
                    object_type: "dcim.cable".into(),
                    netbox_id: cable_id,
                    netbox_name: cable.label.clone(),
                    reason: format!(
                        "side {side} has unsupported termination type {}{hint}",
                        term.object_type
                    ),
                });
            }
        }
    }
    for cable_type in seen_cable_types {
        unresolved.push(Unresolved {
            kind: "cable_type".into(),
            object_type: "dcim.cable-type".into(),
            netbox_id: None,
            netbox_name: Some(cable_type),
            reason: "no connector_type or medium is authored for this cable type; add a \
                     `cable_types` entry to the map"
                .into(),
        });
    }

    let devices_on_cables: BTreeSet<u64> = endpoints.values().map(|e| e.owner).collect();
    let mut netbox_devices: Vec<_> = snapshot
        .devices
        .iter()
        .filter(|device| devices_on_cables.contains(&device.id))
        .collect();
    netbox_devices.sort_by_key(|device| device.id);
    let mut name_counts: HashMap<&str, usize> = HashMap::new();
    for device in &snapshot.devices {
        if let Some(name) = device.name.as_deref() {
            *name_counts.entry(name).or_default() += 1;
        }
    }

    let mut map = NetBoxMap::new();
    let mut suggestions = Vec::new();
    // Design device -> the NetBox device that matched it exactly.
    let mut claimed_devices: BTreeMap<String, u64> = BTreeMap::new();
    let mut pending_devices = Vec::new();
    for device in &netbox_devices {
        let Some(name) = device.name.as_deref() else {
            unresolved.push(Unresolved {
                kind: "device".into(),
                object_type: DEVICE_TYPE.into(),
                netbox_id: Some(device.id),
                netbox_name: None,
                reason: "the NetBox device has no name to match".into(),
            });
            continue;
        };
        if catalog.device(name).is_some() && name_counts.get(name) == Some(&1) {
            claimed_devices.insert(name.to_string(), device.id);
            map.devices.push(MapDevice {
                netbox_id: device.id,
                design_path: name.to_string(),
            });
        } else {
            pending_devices.push((*device, name));
        }
    }
    for (device, name) in pending_devices {
        let pool: Vec<String> = catalog
            .candidates(name)
            .into_iter()
            .filter(|path| !claimed_devices.contains_key(path))
            .collect();
        let candidates: Vec<Candidate> =
            ranked(name, pool.iter().map(|path| (path.as_str(), path.as_str())))
                .into_iter()
                .map(|(path, match_kind, confidence)| {
                    let design = catalog.device(path).expect("candidate comes from catalog");
                    Candidate {
                        design_path: path.to_string(),
                        match_kind,
                        confidence,
                        device_type: Some(design.device_type),
                        tier: design.tier.clone(),
                    }
                })
                .collect();
        push_suggestion_or_unresolved(
            &mut suggestions,
            &mut unresolved,
            SuggestionKind::Device,
            DEVICE_TYPE,
            device.id,
            Some(name),
            candidates,
            if name_counts.get(name) > Some(&1) {
                "the NetBox name is shared by several devices"
            } else {
                "no design device is named like it"
            },
        );
    }

    // Ports. The device context is the exact design device of the owner, else
    // the best suggested one (then no port is promoted to the map).
    let suggested_device: HashMap<u64, String> = suggestions
        .iter()
        .filter(|s| s.kind == SuggestionKind::Device)
        .filter_map(|s| {
            s.candidates
                .first()
                .map(|c| (s.netbox_id, c.design_path.clone()))
        })
        .collect();
    let exact_device: HashMap<u64, &str> = map
        .devices
        .iter()
        .map(|d| (d.netbox_id, d.design_path.as_str()))
        .collect();
    // Design port -> the NetBox ports that match it exactly. One claimant is a
    // map entry; several are ambiguous and none of them is promoted.
    let mut port_claims: BTreeMap<String, Vec<&Endpoint>> = BTreeMap::new();
    let mut port_pending = Vec::new();
    for endpoint in endpoints.values() {
        let Some(design_device) = exact_device.get(&endpoint.owner).copied() else {
            port_pending.push(endpoint);
            continue;
        };
        let device = catalog
            .device(design_device)
            .expect("exact device is in catalog");
        let exact = device.ports.iter().find(|port| {
            port.as_str() == endpoint.name || **port == format!("{design_device}/{}", endpoint.name)
        });
        match exact {
            Some(port) => port_claims.entry(port.clone()).or_default().push(endpoint),
            None => port_pending.push(endpoint),
        }
    }
    for (design_port, claimants) in port_claims {
        if let [only] = claimants.as_slice() {
            map.ports.push(MapPort {
                object_type: only.object_type.to_string(),
                netbox_id: only.id,
                design_path: design_port.to_string(),
            });
        } else {
            for endpoint in claimants {
                unresolved.push(Unresolved {
                    kind: "port".into(),
                    object_type: endpoint.object_type.into(),
                    netbox_id: Some(endpoint.id),
                    netbox_name: Some(endpoint.name.into()),
                    reason: format!(
                        "several NetBox ports match design port {design_port:?} exactly"
                    ),
                });
            }
        }
    }

    for endpoint in port_pending {
        let context = exact_device
            .get(&endpoint.owner)
            .copied()
            .or_else(|| suggested_device.get(&endpoint.owner).map(String::as_str));
        let Some(design_device) = context else {
            unresolved.push(Unresolved {
                kind: "port".into(),
                object_type: endpoint.object_type.into(),
                netbox_id: Some(endpoint.id),
                netbox_name: Some(endpoint.name.into()),
                reason: "its NetBox device has no design device candidate".into(),
            });
            continue;
        };
        let device = catalog
            .device(design_device)
            .expect("candidate is in catalog");
        let prefix = format!("{design_device}/");
        let mapped: BTreeSet<&str> = map.ports.iter().map(|p| p.design_path.as_str()).collect();
        let candidates: Vec<Candidate> = ranked_ports(
            endpoint.name,
            device
                .ports
                .iter()
                .filter(|port| !mapped.contains(port.as_str()))
                .map(|port| (port.as_str(), port.strip_prefix(&prefix).unwrap_or(port))),
        )
        .into_iter()
        .map(|(path, match_kind, confidence)| Candidate {
            design_path: path.to_string(),
            match_kind,
            confidence,
            device_type: None,
            tier: None,
        })
        .collect();
        push_suggestion_or_unresolved(
            &mut suggestions,
            &mut unresolved,
            SuggestionKind::Port,
            endpoint.object_type,
            endpoint.id,
            Some(endpoint.name),
            candidates,
            "no port of the candidate design device looks like it",
        );
    }

    suggestions.sort_by(|a, b| {
        (a.kind as u8, &a.object_type, a.netbox_id).cmp(&(
            b.kind as u8,
            &b.object_type,
            b.netbox_id,
        ))
    });
    unresolved.sort_by(|a, b| {
        (&a.kind, &a.object_type, a.netbox_id, &a.netbox_name).cmp(&(
            &b.kind,
            &b.object_type,
            b.netbox_id,
            &b.netbox_name,
        ))
    });
    MapProposal {
        format: NETBOX_MAP_PROPOSAL_FORMAT.to_string(),
        map,
        suggestions,
        unresolved,
    }
}

#[allow(clippy::too_many_arguments)]
fn push_suggestion_or_unresolved(
    suggestions: &mut Vec<Suggestion>,
    unresolved: &mut Vec<Unresolved>,
    kind: SuggestionKind,
    object_type: &str,
    netbox_id: u64,
    netbox_name: Option<&str>,
    candidates: Vec<Candidate>,
    no_candidate_reason: &str,
) {
    match candidates.first() {
        Some(best) => suggestions.push(Suggestion {
            kind,
            object_type: object_type.to_string(),
            netbox_id,
            netbox_name: netbox_name.map(str::to_string),
            match_kind: best.match_kind,
            confidence: best.confidence,
            candidates,
        }),
        None => unresolved.push(Unresolved {
            kind: match kind {
                SuggestionKind::Device => "device",
                SuggestionKind::Port => "port",
            }
            .into(),
            object_type: object_type.to_string(),
            netbox_id: Some(netbox_id),
            netbox_name: netbox_name.map(str::to_string),
            reason: no_candidate_reason.to_string(),
        }),
    }
}

/// Lowercase alphanumerics only.
fn normalize(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn last_segment(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Alphanumeric tokens, split at punctuation and at letter/digit boundaries.
fn tokens(value: &str) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    let mut current = String::new();
    let mut last_digit = None;
    for c in value.chars().flat_map(char::to_lowercase) {
        if !c.is_alphanumeric() {
            if !current.is_empty() {
                tokens.insert(std::mem::take(&mut current));
            }
            last_digit = None;
            continue;
        }
        let digit = c.is_ascii_digit();
        if last_digit.is_some_and(|previous| previous != digit) && !current.is_empty() {
            tokens.insert(std::mem::take(&mut current));
        }
        current.push(c);
        last_digit = Some(digit);
    }
    if !current.is_empty() {
        tokens.insert(current);
    }
    tokens
}

fn jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    let shared = a.intersection(b).count();
    let all = a.union(b).count();
    if all == 0 {
        0.0
    } else {
        shared as f64 / all as f64
    }
}

/// A path with its generate index groups `[n]` taken out, and the values of those indices, in
/// order. An index is spelled with raw brackets; an escaped identifier spells its own as `%5B`.
pub fn strip_indices(path: &str) -> (String, Vec<String>) {
    let mut stripped = String::with_capacity(path.len());
    let mut indices = Vec::new();
    let bytes = path.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'[' {
            let digits = bytes[at + 1..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            if digits > 0 && bytes.get(at + 1 + digits) == Some(&b']') {
                indices.push(path[at + 1..at + 1 + digits].to_owned());
                at += digits + 2;
                continue;
            }
        }
        let c = path[at..].chars().next().expect("a character");
        stripped.push(c);
        at += c.len_utf8();
    }
    (stripped, indices)
}

/// The numbers a query names: its all-digit tokens, without leading zeros.
pub fn query_numbers(query_tokens: &BTreeSet<String>) -> BTreeSet<String> {
    query_tokens
        .iter()
        .filter(|t| t.bytes().all(|b| b.is_ascii_digit()))
        .map(|t| t.trim_start_matches('0').to_owned())
        .collect()
}

/// How many index positions of a path hold a number the query names.
pub fn hits_of(indices: &[String], numbers: &BTreeSet<String>) -> usize {
    indices
        .iter()
        .filter(|i| numbers.contains(i.trim_start_matches('0')))
        .count()
}

/// The likeness of a design path to a query (RT-ARCH-1036): the token-set overlap J of the query
/// with the path's tokens taken without its index groups, raised a little by each index position
/// that holds a number of the query. `0.0` when the two share no token. The rounded score is
/// nondecreasing in `hits` and stays below the 0.6 of a matching last segment. Both tracks use it.
pub fn likeness(query: &BTreeSet<String>, stripped_tokens: &BTreeSet<String>, hits: usize) -> f64 {
    f64::from(likeness_ranker(query, stripped_tokens)(hits)) / 10_000.0
}

/// Score in basis points with the token overlap computed once for a path pattern.
pub(crate) fn likeness_ranker(
    query: &BTreeSet<String>,
    stripped_tokens: &BTreeSet<String>,
) -> impl Fn(usize) -> u32 {
    let j = jaccard(query, stripped_tokens);
    move |hits| {
        let h = hits as f64;
        (0.5 * j * (1.0 + 0.1 * h / (h + 1.0)) * 10_000.0).round() as u32
    }
}

/// The tokens of a path, as `likeness` reads them.
pub fn path_tokens(stripped: &str) -> BTreeSet<String> {
    tokens(stripped)
}

/// The tokens of a query.
pub fn query_tokens(name: &str) -> BTreeSet<String> {
    tokens(name)
}

/// Rank design device paths against a NetBox device name as `propose_map` does: at most five,
/// best first, ties in natural path order. For the laws that compare the two tracks.
pub fn rank_devices(name: &str, paths: &[String]) -> Vec<(String, f64)> {
    ranked(name, paths.iter().map(|p| (p.as_str(), p.as_str())))
        .into_iter()
        .map(|(path, _, score)| (path.to_owned(), score))
        .collect()
}

/// Rank `(design path, text to compare)` pairs against a NetBox device name.
/// Only name likeness ranks; no class is read from the name.
fn ranked<'a>(
    name: &str,
    candidates: impl Iterator<Item = (&'a str, &'a str)>,
) -> Vec<(&'a str, MatchKind, f64)> {
    let normalized = normalize(name);
    let name_tokens = tokens(name);
    let numbers = query_numbers(&name_tokens);
    let mut scored: Vec<(&str, MatchKind, f64)> = candidates
        .filter_map(|(path, _)| {
            if normalized.is_empty() {
                return None;
            }
            if normalize(path) == normalized {
                return Some((path, MatchKind::Normalized, 0.9));
            }
            if normalize(last_segment(path)) == normalized {
                return Some((path, MatchKind::Inferred, 0.6));
            }
            let (stripped, indices) = strip_indices(path);
            let score = likeness(
                &name_tokens,
                &tokens(&stripped),
                hits_of(&indices, &numbers),
            );
            (score > 0.0).then_some((path, MatchKind::Inferred, score))
        })
        .collect();
    sort_ranked(&mut scored);
    scored
}

/// Rank the ports of one design device against a NetBox port name.
fn ranked_ports<'a>(
    name: &str,
    candidates: impl Iterator<Item = (&'a str, &'a str)>,
) -> Vec<(&'a str, MatchKind, f64)> {
    let normalized = normalize(name);
    let ordinal = trailing_number(name);
    let mut scored: Vec<(&str, MatchKind, f64)> = candidates
        .filter_map(|(path, relative)| {
            if normalized.is_empty() {
                return None;
            }
            if normalize(relative) == normalized || normalize(last_segment(path)) == normalized {
                return Some((path, MatchKind::Normalized, 0.9));
            }
            match (ordinal, trailing_number(relative)) {
                (Some(left), Some(right)) if left == right => {
                    Some((path, MatchKind::Inferred, 0.4))
                }
                _ => None,
            }
        })
        .collect();
    sort_ranked(&mut scored);
    scored
}

fn sort_ranked(scored: &mut Vec<(&str, MatchKind, f64)>) {
    scored.sort_by(|a, b| {
        b.2.partial_cmp(&a.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| fabric_model::path_order::compare_paths(a.0, b.0))
    });
    scored.truncate(MAX_CANDIDATES);
}

fn trailing_number(value: &str) -> Option<u64> {
    let digits: String = value
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netbox::NetBoxSnapshot;
    use crate::test_support::{cable, design, termination};
    use serde_json::json;

    fn iface(id: u64, name: &str, device: u64) -> serde_json::Value {
        termination("dcim.interface", id, name, device)
    }

    fn snapshot_of(
        devices: Vec<(u64, Option<&str>)>,
        cables: Vec<serde_json::Value>,
    ) -> NetBoxSnapshot {
        let devices = json!({"count": devices.len(), "next": null, "results":
            devices.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>()});
        let cables = json!({"count": cables.len(), "next": null, "results": cables});
        NetBoxSnapshot::from_pages(&devices.to_string(), &cables.to_string()).unwrap()
    }

    fn connected(id: u64, a: serde_json::Value, b: serde_json::Value) -> serde_json::Value {
        cable(id, "connected", a, b)
    }

    #[test]
    fn the_map_holds_exact_matches_and_a_renamed_device_is_only_a_suggestion() {
        // Device 5 is named exactly like a design device; device 6 is a renamed
        // leaf0 ("DC-Leaf0"). Interface names are the design port tails.
        let snapshot = snapshot_of(
            vec![(5, Some("dc/spine0")), (6, Some("DC-Leaf0"))],
            vec![connected(100, iface(50, "p0", 5), iface(60, "P0", 6))],
        );
        let proposal = propose_map(&snapshot, &design());

        assert_eq!(
            proposal.map.devices,
            vec![MapDevice {
                netbox_id: 5,
                design_path: "dc/spine0".into()
            }]
        );
        assert_eq!(
            proposal.map.ports,
            vec![MapPort {
                object_type: "dcim.interface".into(),
                netbox_id: 50,
                design_path: "dc/spine0/p0".into()
            }]
        );
        assert!(!proposal.map.devices.iter().any(|d| d.netbox_id == 6));
        assert!(!proposal.map.ports.iter().any(|p| p.netbox_id == 60));

        let device = proposal
            .suggestions
            .iter()
            .find(|s| s.kind == SuggestionKind::Device)
            .unwrap();
        assert_eq!(device.netbox_id, 6);
        assert_eq!(device.match_kind, MatchKind::Normalized);
        assert_eq!(device.candidates[0].design_path, "dc/leaf0");
        // The port is suggested against the suggested device, never promoted.
        let port = proposal
            .suggestions
            .iter()
            .find(|s| s.kind == SuggestionKind::Port)
            .unwrap();
        assert_eq!(port.netbox_id, 60);
        assert_eq!(port.candidates[0].design_path, "dc/leaf0/p0");
        assert_eq!(port.match_kind, MatchKind::Normalized);
        // The proposal's map is a valid map for the design.
        proposal.map.check_against_design(&design()).unwrap();
    }

    #[test]
    fn name_tokens_rank_candidates_but_never_set_a_device_class() {
        // The NetBox name says "leaf" and "spine"; the design says what each
        // candidate is.
        let snapshot = snapshot_of(
            vec![(5, Some("lab leaf spine 0")), (6, Some("dc/leaf0"))],
            vec![connected(100, iface(50, "p0", 5), iface(60, "p0", 6))],
        );
        let proposal = propose_map(&snapshot, &design());
        let suggestion = proposal
            .suggestions
            .iter()
            .find(|s| s.kind == SuggestionKind::Device && s.netbox_id == 5)
            .unwrap();
        assert_eq!(suggestion.match_kind, MatchKind::Inferred);
        for candidate in &suggestion.candidates {
            let design = design();
            let desired = design.device(&candidate.design_path).unwrap();
            assert_eq!(candidate.device_type, Some(desired.device_type));
            assert_eq!(candidate.tier, desired.tier);
        }
        let by_path: BTreeMap<_, _> = suggestion
            .candidates
            .iter()
            .map(|c| (c.design_path.as_str(), c))
            .collect();
        assert_eq!(by_path["dc/spine0"].tier.as_deref(), Some("spine"));
        // Name likeness is only a rank: leaf0 is already claimed exactly.
        assert!(!by_path.contains_key("dc/leaf0"));
        assert!(proposal.map.devices.iter().all(|d| d.netbox_id != 5));
    }

    #[test]
    fn devices_without_a_candidate_a_name_or_a_unique_name_are_unresolved() {
        let snapshot = snapshot_of(
            vec![
                (5, Some("zzz")),
                (6, None),
                (7, Some("dc/leaf0")),
                (8, Some("dc/leaf0")),
            ],
            vec![
                connected(100, iface(50, "p0", 5), iface(60, "p0", 6)),
                connected(101, iface(70, "p0", 7), iface(80, "p0", 8)),
            ],
        );
        let proposal = propose_map(&snapshot, &design());
        assert!(proposal.map.devices.is_empty());
        let device_ids: Vec<u64> = proposal
            .unresolved
            .iter()
            .filter(|u| u.kind == "device")
            .filter_map(|u| u.netbox_id)
            .collect();
        assert!(device_ids.contains(&5) && device_ids.contains(&6));
        // A name shared by two NetBox devices is not an exact match for either.
        assert!(proposal
            .suggestions
            .iter()
            .any(|s| s.kind == SuggestionKind::Device && s.netbox_id == 7));
    }

    #[test]
    fn planned_cables_are_ignored_and_other_cable_facts_are_listed() {
        let power = cable(
            102,
            "connected",
            termination("dcim.powerport", 900, "psu0", 5),
            termination("dcim.poweroutlet", 901, "out0", 6),
        );
        let planned = cable(103, "planned", iface(51, "p1", 5), iface(61, "p1", 6));
        let decommissioning = cable(
            104,
            "decommissioning",
            iface(52, "p2", 5),
            iface(62, "p2", 6),
        );
        let snapshot = snapshot_of(
            vec![(5, Some("dc/spine0")), (6, Some("dc/leaf0"))],
            vec![
                connected(100, iface(50, "p0", 5), iface(60, "p0", 6)),
                power,
                planned,
                decommissioning,
            ],
        );
        let proposal = propose_map(&snapshot, &design());
        let reasons: Vec<&str> = proposal
            .unresolved
            .iter()
            .map(|u| u.reason.as_str())
            .collect();
        assert!(
            reasons.iter().any(|r| r.contains("dcim.powerport")),
            "{reasons:?}"
        );
        assert!(
            reasons.iter().any(|r| r.contains("decommissioning_cables")),
            "{reasons:?}"
        );
        assert!(proposal.unresolved.iter().any(|u| u.kind == "cable_type"));
        // Neither the planned cable's ports nor a power port is mapped.
        assert!(proposal
            .map
            .ports
            .iter()
            .all(|p| p.netbox_id != 51 && p.netbox_id != 900));
        assert!(proposal.map.excluded_termination_types.is_empty());
        assert_eq!(proposal.map.decommissioning_cables, None);
    }

    #[test]
    fn a_proposal_round_trips_and_is_not_a_map() {
        let snapshot = snapshot_of(
            vec![(5, Some("dc/spine0")), (6, Some("DC-Leaf0"))],
            vec![connected(100, iface(50, "p0", 5), iface(60, "P0", 6))],
        );
        let proposal = propose_map(&snapshot, &design());
        let encoded = proposal.encode().unwrap();
        assert_eq!(MapProposal::decode(encoded.as_bytes()).unwrap(), proposal);
        // The proposal is rejected where a map is expected, and a map where a
        // proposal is expected.
        let as_map = NetBoxMap::decode(encoded.as_bytes())
            .unwrap_err()
            .to_string();
        assert!(as_map.contains(NETBOX_MAP_PROPOSAL_FORMAT), "{as_map}");
        let map_text = proposal.map.encode().unwrap();
        assert!(MapProposal::decode(map_text.as_bytes()).is_err());
        // Unknown fields are rejected.
        let extra = encoded.replacen("\"suggestions\"", "\"extra\": 1, \"suggestions\"", 1);
        assert!(MapProposal::decode(extra.as_bytes()).is_err());
        // The saved `map` object is a map.
        let value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        let saved = serde_json::to_vec(&value["map"]).unwrap();
        assert_eq!(NetBoxMap::decode(&saved).unwrap(), proposal.map);
    }
}
