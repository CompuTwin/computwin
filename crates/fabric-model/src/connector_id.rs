//! Single source of truth for ConnectorDef ID construction and parsing.
//!
//! Every site that builds a connector ID calls this module. The forms are:
//!
//!   * Direct device:        `c.{src}.to.{dst}`
//!   * Patch leg (src side): `c.{src}.to.{dst}:patch:src:{leg}`
//!   * Patch leg (dst side): `c.{src}.to.{dst}:patch:dst:{leg}`
//!   * Patch leg (pattern):  `c.{src}.to.{dst}:patch:src-pattern:{leg}`
//!   * Trunk leg (src side): `c.{src}.to.{dst}:trunk:src:{leg}`
//!   * Trunk leg (dst side): `c.{src}.to.{dst}:trunk:dst:{leg}`
//!   * Panel face:           `{panel_path}.p{position}.{front|back}`
//!
//! At hyperscale (2GW: ~10M connector IDs) the direct-device form alone
//! cost ~1 GB of String allocations because each ID was a 100+ char
//! concatenation of two long port paths. This module consolidates
//! construction in one place so the direct-device form can be replaced
//! with a compact versioned 128-bit digest representation (`c-{32-hex}`) without
//! every call site needing to know about it.
//!
//! Panel-face IDs keep their structured form because downstream tooling
//! (cable_naming, fabric-engine, fabric-artifacts, viewer)
//! parses them back out for panel routing.
//!
//! Generated cable mate keys use a separate, lossless field encoding: v1 keys
//! whose UTF-8 byte-length-prefixed fields cannot collide when opaque paths
//! contain the punctuation a plain joined spelling would use as a delimiter.

use std::fmt::{self, Write as _};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

/// Which side of a patch panel a connector is bound to.
///
/// Several crates used to define this enum locally; centralising it
/// here lets the helper functions and parsers be the canonical home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanelSide {
    Front,
    Back,
}

impl PanelSide {
    /// Lowercase suffix used in panel-face IDs.
    pub fn as_str(self) -> &'static str {
        match self {
            PanelSide::Front => "front",
            PanelSide::Back => "back",
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            PanelSide::Front => PanelSide::Back,
            PanelSide::Back => PanelSide::Front,
        }
    }
}

// ── Direct device connectors ──────────────────────────────────────

/// Hash a directional `(src_path, dst_path)` pair into a stable 128-bit
/// fingerprint. Direction is preserved — `(a, b)` and `(b, a)` produce
/// different fingerprints — because the two ends of a cable are
/// distinct connector records sharing a `mate_key`.
///
/// The byte contract is domain-separated, length-prefixed SHA-256 v1 and
/// therefore independent of Rust's runtime hasher implementation. Keeping
/// 128 bits here avoids compressing two exact paths into the graph's 64-bit
/// physical-ID collision-witness boundary prematurely.
pub fn direct_hash(src_path: &str, dst_path: &str) -> u128 {
    let mut hasher = Sha256::new();
    hasher.update(b"computwin.dsl.direct-connector-id.v1\0");
    for path in [src_path, dst_path] {
        hasher.update((path.len() as u64).to_be_bytes());
        hasher.update(path.as_bytes());
    }
    let digest = hasher.finalize();
    u128::from_be_bytes(
        digest[..16]
            .try_into()
            .expect("SHA-256 always contains sixteen bytes"),
    )
}

/// Build a direct device-connector ID for the `src→dst` direction.
/// Returns the typed enum form. Display: `c-{32-hex}`.
pub fn direct(src_path: &str, dst_path: &str) -> ConnectorId {
    ConnectorId::Direct(direct_hash(src_path, dst_path))
}

// ── Through-panel patch / trunk legs ─────────────────────────────

/// Patch-leg ID on the source side: from compute NIC to source panel
/// front.
pub fn patch_src(src_path: &str, dst_path: &str, leg: &str) -> String {
    format!(
        "c-{:032x}:patch:src:{}",
        direct_hash(src_path, dst_path),
        leg
    )
}

pub fn patch_src_pattern(src_path: &str, dst_path: &str, leg: &str) -> String {
    format!(
        "c-{:032x}:patch:src-pattern:{}",
        direct_hash(src_path, dst_path),
        leg
    )
}

pub fn patch_dst(src_path: &str, dst_path: &str, leg: &str) -> String {
    format!(
        "c-{:032x}:patch:dst:{}",
        direct_hash(src_path, dst_path),
        leg
    )
}

pub fn patch_dst_pattern(src_path: &str, dst_path: &str, leg: &str) -> String {
    format!(
        "c-{:032x}:patch:dst-pattern:{}",
        direct_hash(src_path, dst_path),
        leg
    )
}

pub fn trunk_src(src_path: &str, dst_path: &str, leg: &str) -> String {
    format!(
        "c-{:032x}:trunk:src:{}",
        direct_hash(src_path, dst_path),
        leg
    )
}

pub fn trunk_dst(src_path: &str, dst_path: &str, leg: &str) -> String {
    format!(
        "c-{:032x}:trunk:dst:{}",
        direct_hash(src_path, dst_path),
        leg
    )
}

// ── Panel-face connectors ────────────────────────────────────────

/// Build a panel-face connector ID. Returns the typed enum form.
/// Display: `{panel_path}.p{position}.{side}`.
///
/// The enum fields are structural. The string form exists for persistence and
/// display; exact consumers use [`ConnectorId::PanelFace`] directly rather
/// than recovering ownership by parsing the display spelling.
pub fn panel_face(panel_path: &str, position: u32, side: PanelSide) -> ConnectorId {
    ConnectorId::PanelFace(Box::new(PanelFaceData {
        panel_path: panel_path.into(),
        position,
        side,
    }))
}

/// Reference to the components of a parsed panel-face connector ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelFaceRef<'a> {
    pub panel_path: &'a str,
    pub position: u32,
    pub side: PanelSide,
}

/// Parse a panel-face connector ID. Returns `None` for direct,
/// patch-leg, or trunk-leg IDs.
pub fn parse_panel_face(connector_id: &str) -> Option<PanelFaceRef<'_>> {
    let (without_side, side) = if let Some(base) = connector_id.strip_suffix(".front") {
        (base, PanelSide::Front)
    } else if let Some(base) = connector_id.strip_suffix(".back") {
        (base, PanelSide::Back)
    } else {
        return None;
    };

    let pos_idx = without_side.rfind(".p")?;
    let position = without_side[pos_idx + 2..].parse::<u32>().ok()?;
    Some(PanelFaceRef {
        panel_path: &without_side[..pos_idx],
        position,
        side,
    })
}

// ── Generated cable mate keys ─────────────────────────────────────

fn decimal_digits(mut value: usize) -> usize {
    let mut digits = 1;
    while value >= 10 {
        value /= 10;
        digits += 1;
    }
    digits
}

fn encoded_text_len(value: &str) -> usize {
    // `T<UTF-8-byte-length>:<bytes>;`
    3 + decimal_digits(value.len()) + value.len()
}

fn encoded_u32_len(value: u32) -> usize {
    // `U<decimal>;`
    2 + decimal_digits(value as usize)
}

fn push_text_field(output: &mut String, value: &str) {
    output.push('T');
    write!(output, "{}", value.len()).expect("writing to String cannot fail");
    output.push(':');
    output.push_str(value);
    output.push(';');
}

fn push_u32_field(output: &mut String, value: u32) {
    output.push('U');
    write!(output, "{value}").expect("writing to String cannot fail");
    output.push(';');
}

/// Build the default direct cable mate key.
pub fn direct_mate_key(src_path: &str, dst_path: &str) -> String {
    const PREFIX: &str = "direct.v1.";
    let mut output = String::with_capacity(
        PREFIX.len() + encoded_text_len(src_path) + encoded_text_len(dst_path),
    );
    output.push_str(PREFIX);
    push_text_field(&mut output, src_path);
    push_text_field(&mut output, dst_path);
    output
}

/// Build the default grouped-face direct cable mate key.
pub fn grouped_direct_mate_key(src_face: &str, dst_face: &str) -> String {
    const PREFIX: &str = "direct.face.v1.";
    let mut output = String::with_capacity(
        PREFIX.len() + encoded_text_len(src_face) + encoded_text_len(dst_face),
    );
    output.push_str(PREFIX);
    push_text_field(&mut output, src_face);
    push_text_field(&mut output, dst_face);
    output
}

/// Build the default source-side patch cable mate key; it names the source panel.
pub fn source_patch_mate_key(src_face: &str, source_panel: &str, front_position: u32) -> String {
    const PREFIX: &str = "patch.src.v1.";
    let mut output = String::with_capacity(
        PREFIX.len()
            + encoded_text_len(src_face)
            + encoded_text_len(source_panel)
            + encoded_u32_len(front_position),
    );
    output.push_str(PREFIX);
    push_text_field(&mut output, src_face);
    push_text_field(&mut output, source_panel);
    push_u32_field(&mut output, front_position);
    output
}

/// Build the default panel-to-panel trunk cable mate key.
pub fn trunk_mate_key(
    source_panel: &str,
    source_back: u32,
    target_panel: &str,
    target_back: u32,
) -> String {
    const PREFIX: &str = "trunk.v1.";
    let mut output = String::with_capacity(
        PREFIX.len()
            + encoded_text_len(source_panel)
            + encoded_u32_len(source_back)
            + encoded_text_len(target_panel)
            + encoded_u32_len(target_back),
    );
    output.push_str(PREFIX);
    push_text_field(&mut output, source_panel);
    push_u32_field(&mut output, source_back);
    push_text_field(&mut output, target_panel);
    push_u32_field(&mut output, target_back);
    output
}

/// Build the default target-side patch/drop cable mate key; it names the target panel.
pub fn target_patch_mate_key(target_panel: &str, dst_face: &str, front_position: u32) -> String {
    const PREFIX: &str = "drop.dst.v1.";
    let mut output = String::with_capacity(
        PREFIX.len()
            + encoded_text_len(target_panel)
            + encoded_text_len(dst_face)
            + encoded_u32_len(front_position),
    );
    output.push_str(PREFIX);
    push_text_field(&mut output, target_panel);
    push_text_field(&mut output, dst_face);
    push_u32_field(&mut output, front_position);
    output
}

/// Build an NVLink mate key.
pub fn nvlink_mate_key(src_path: &str, dst_path: &str) -> String {
    const PREFIX: &str = "nvlink-v1.";
    let mut output = String::with_capacity(
        PREFIX.len() + encoded_text_len(src_path) + encoded_text_len(dst_path),
    );
    output.push_str(PREFIX);
    push_text_field(&mut output, src_path);
    push_text_field(&mut output, dst_path);
    output
}

// ── Typed ConnectorId enum ───────────────────────────────────────
//
// Packed representation of a connector identity. Replaces the
// previous `String` identity on `ConnectorDef`. Two variants cover
// every production use case:
//
//   * `Direct(u128)` — a versioned 128-bit digest of the (src, dst) port pair.
//     Display: `c-{32-hex}`. Storage: 16 bytes inline (plus enum tag).
//
//   * `PanelFace(Box<PanelFaceData>)` — a structured panel-face
//     identity with panel path, position, and side. Boxed so the
//     Direct variant stays cheap (we have ~10⁷ direct connectors per
//     hyperscale fabric and a few × 10⁴ panel-face connectors).
//     Display: `{panel_path}.p{position}.{front,back}`.
//
//   * `Opaque(Box<str>)` — an unrecognized authored identity retained
//     byte-for-byte. It is never guessed into another connector kind.
//
// Serializes as a plain string in the displayed form.

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PanelFaceData {
    pub panel_path: String,
    pub position: u32,
    pub side: PanelSide,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ConnectorId {
    Direct(u128),
    PanelFace(Box<PanelFaceData>),
    Opaque(Box<str>),
}

impl ConnectorId {
    pub fn direct_for_pair(src_path: &str, dst_path: &str) -> Self {
        ConnectorId::Direct(direct_hash(src_path, dst_path))
    }

    pub fn panel_face_at(panel_path: &str, position: u32, side: PanelSide) -> Self {
        ConnectorId::PanelFace(Box::new(PanelFaceData {
            panel_path: panel_path.into(),
            position,
            side,
        }))
    }

    /// Parse a string-form connector ID into the typed representation.
    /// Accepts:
    ///   * `c-{32-hex}`               → Direct
    ///   * `{path}.p{N}.{front,back}` → PanelFace
    /// Unrecognized input remains an exact opaque identity. Parsing never
    /// hashes or classifies it heuristically.
    pub fn parse(s: &str) -> Self {
        if let Some(face) = parse_panel_face(s) {
            return ConnectorId::PanelFace(Box::new(PanelFaceData {
                panel_path: face.panel_path.into(),
                position: face.position,
                side: face.side,
            }));
        }
        if let Some(hex) = s.strip_prefix("c-") {
            if hex.len() == 32 {
                if let Ok(v) = u128::from_str_radix(hex, 16) {
                    return ConnectorId::Direct(v);
                }
            }
        }
        ConnectorId::Opaque(s.into())
    }
}

impl fmt::Display for ConnectorId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConnectorId::Direct(h) => write!(f, "c-{h:032x}"),
            ConnectorId::PanelFace(face) => write!(
                f,
                "{}.p{}.{}",
                face.panel_path,
                face.position,
                face.side.as_str()
            ),
            ConnectorId::Opaque(value) => f.write_str(value),
        }
    }
}

impl From<String> for ConnectorId {
    fn from(s: String) -> Self {
        Self::parse(&s)
    }
}

impl From<&str> for ConnectorId {
    fn from(s: &str) -> Self {
        Self::parse(s)
    }
}

impl Default for ConnectorId {
    fn default() -> Self {
        ConnectorId::Direct(0)
    }
}

impl Serialize for ConnectorId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ConnectorId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s: String = String::deserialize(deserializer)?;
        Ok(ConnectorId::parse(&s))
    }
}

#[cfg(test)]
mod typed_tests {
    use super::*;

    #[test]
    fn typed_direct_round_trips_through_string() {
        let cid = ConnectorId::direct_for_pair("a.b.c", "d.e.f");
        let s = cid.to_string();
        assert_eq!(s, "c-4effe7bb08aa4c8b0b0621264b0d2023");
        assert_eq!(ConnectorId::parse(&s), cid);
    }

    #[test]
    fn typed_panel_face_round_trips_through_string() {
        let cid = ConnectorId::panel_face_at("DC.r0.PANEL_0", 7, PanelSide::Front);
        assert_eq!(cid.to_string(), "DC.r0.PANEL_0.p7.front");
        assert_eq!(ConnectorId::parse(&cid.to_string()), cid);
    }

    #[test]
    fn parse_unknown_direct_form_preserves_exact_opaque_identity() {
        // Strings that aren't `c-{32-hex}` and aren't a panel-face form stay
        // exact. There is no implicit hash or migration.
        let a = ConnectorId::parse("c.r0.leaf0.p0.to.r0.compute0.nic0");
        let b = ConnectorId::parse("c.r0.leaf0.p0.to.r0.compute0.nic0");
        assert_eq!(a, b);
        assert!(
            matches!(&a, ConnectorId::Opaque(value) if value.as_ref() == "c.r0.leaf0.p0.to.r0.compute0.nic0")
        );
        assert_eq!(a.to_string(), "c.r0.leaf0.p0.to.r0.compute0.nic0");
        assert_ne!(
            a,
            ConnectorId::direct_for_pair("r0.leaf0.p0", "r0.compute0.nic0"),
            "a dotted form is retained but not reclassified as a typed direct connector",
        );
    }

    #[test]
    fn typed_eq_and_hash_consistent() {
        use std::collections::HashSet;
        let mut s = HashSet::new();
        s.insert(ConnectorId::direct_for_pair("a", "b"));
        assert!(s.contains(&ConnectorId::direct_for_pair("a", "b")));
        assert!(!s.contains(&ConnectorId::direct_for_pair("b", "a")));
    }

    #[test]
    fn typed_serde_round_trip() {
        let cid = ConnectorId::panel_face_at("DC.r0.PANEL_0", 3, PanelSide::Back);
        let json = serde_json::to_string(&cid).unwrap();
        // Should be a plain string.
        assert!(json.starts_with("\"DC.r0.PANEL_0.p3.back"));
        let back: ConnectorId = serde_json::from_str(&json).unwrap();
        assert_eq!(cid, back);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_is_directional() {
        // src→dst and dst→src should produce DIFFERENT IDs because they
        // represent the two ends of a cable, both kept as distinct
        // connector records sharing a mate_key.
        let a = direct("DC.r0.leaf0.p0", "DC.r0.compute0.nic0");
        let b = direct("DC.r0.compute0.nic0", "DC.r0.leaf0.p0");
        assert_ne!(a, b);
        // and the displayed forms differ too
        assert_ne!(a.to_string(), b.to_string());
    }

    #[test]
    fn direct_is_stable() {
        // Same input → same output across calls.
        let a = direct("DC.HALL.ROW.RACK.leaf.p0", "DC.HALL.ROW.RACK.compute.nic0");
        let b = direct("DC.HALL.ROW.RACK.leaf.p0", "DC.HALL.ROW.RACK.compute.nic0");
        assert_eq!(a, b);
    }

    #[test]
    fn direct_separator_prevents_boundary_collision() {
        // "ab" + "c" must hash differently than "a" + "bc".
        let a = direct_hash("ab", "c");
        let b = direct_hash("a", "bc");
        assert_ne!(a, b);
    }

    #[test]
    fn panel_face_round_trips() {
        let id = panel_face("DC.r0.PANEL_0", 5, PanelSide::Front);
        let s = id.to_string();
        assert_eq!(s, "DC.r0.PANEL_0.p5.front");
        let parsed = parse_panel_face(&s).unwrap();
        assert_eq!(parsed.panel_path, "DC.r0.PANEL_0");
        assert_eq!(parsed.position, 5);
        assert_eq!(parsed.side, PanelSide::Front);
    }

    #[test]
    fn panel_face_back_round_trips() {
        let id = panel_face("DC.r0.PANEL_0", 12, PanelSide::Back);
        let s = id.to_string();
        let parsed = parse_panel_face(&s).unwrap();
        assert_eq!(parsed.position, 12);
        assert_eq!(parsed.side, PanelSide::Back);
    }

    #[test]
    fn parse_panel_face_rejects_direct() {
        assert!(parse_panel_face("c-1234567890abcdef").is_none());
    }

    #[test]
    fn parse_panel_face_rejects_partial() {
        assert!(parse_panel_face("rack0.PANEL_0.p3").is_none());
    }

    #[test]
    fn patch_legs_disambiguate() {
        let s = patch_src("a.p0", "b.p0", "1");
        let d = patch_dst("a.p0", "b.p0", "1");
        let sp = patch_src_pattern("a.p0", "b.p0", "1");
        assert_ne!(s, d);
        assert_ne!(s, sp);
    }

    #[test]
    fn generated_connector_keys_are_injective_across_joined_spelling_collisions() {
        let direct_a = ("a-b", "c");
        let direct_b = ("a", "b-c");
        assert_eq!(
            format!("{}-{}", direct_a.0, direct_a.1),
            format!("{}-{}", direct_b.0, direct_b.1),
            "the plain joined spelling collides"
        );
        assert_ne!(
            direct_mate_key(direct_a.0, direct_a.1),
            direct_mate_key(direct_b.0, direct_b.1)
        );
        assert_eq!(
            format!("nvlink-{}-{}", direct_a.0, direct_a.1),
            format!("nvlink-{}-{}", direct_b.0, direct_b.1),
            "the plain joined NVLink spelling has the same boundary collision"
        );
        assert_ne!(
            nvlink_mate_key(direct_a.0, direct_a.1),
            nvlink_mate_key(direct_b.0, direct_b.1)
        );

        let trunk_a = ("a.1", 2, "b", 3);
        let trunk_b = ("a", 1, "2.b", 3);
        assert_eq!(
            format!(
                "trunk.{}.{}.{}.{}",
                trunk_a.0, trunk_a.1, trunk_a.2, trunk_a.3
            ),
            format!(
                "trunk.{}.{}.{}.{}",
                trunk_b.0, trunk_b.1, trunk_b.2, trunk_b.3
            ),
            "the plain joined spelling collides"
        );
        assert_ne!(
            trunk_mate_key(trunk_a.0, trunk_a.1, trunk_a.2, trunk_a.3),
            trunk_mate_key(trunk_b.0, trunk_b.1, trunk_b.2, trunk_b.3)
        );
    }

    #[test]
    fn patch_connector_keys_include_exact_panel_identity() {
        let source_a = ("face", "row-a.panel", 7);
        let source_b = ("face", "row-b.panel", 7);
        let joined_source =
            |face: &str, _source_panel: &str, position| format!("patch.src.{face}.{position}");
        assert_eq!(
            joined_source(source_a.0, source_a.1, source_a.2),
            joined_source(source_b.0, source_b.1, source_b.2),
            "a joined spelling without the source panel cannot distinguish these segments"
        );
        assert_ne!(
            source_patch_mate_key(source_a.0, source_a.1, source_a.2),
            source_patch_mate_key(source_b.0, source_b.1, source_b.2)
        );

        let target_a = ("row-a.panel", "face", 7);
        let target_b = ("row-b.panel", "face", 7);
        let joined_target =
            |_target_panel: &str, face: &str, position| format!("drop.dst.{face}.{position}");
        assert_eq!(
            joined_target(target_a.0, target_a.1, target_a.2),
            joined_target(target_b.0, target_b.1, target_b.2),
            "a joined spelling without the target panel cannot distinguish these segments"
        );
        assert_ne!(
            target_patch_mate_key(target_a.0, target_a.1, target_a.2),
            target_patch_mate_key(target_b.0, target_b.1, target_b.2)
        );
    }

    #[test]
    fn generated_connector_keys_are_versioned_deterministic_and_unicode_safe() {
        let direct = direct_mate_key("", "rack.β-😀");
        assert_eq!(direct, direct_mate_key("", "rack.β-😀"));
        assert_eq!(direct, "direct.v1.T0:;T12:rack.β-😀;");

        let grouped = grouped_direct_mate_key("face.to.left", "面.右");
        assert!(grouped.starts_with("direct.face.v1."));
        assert_eq!(grouped, grouped_direct_mate_key("face.to.left", "面.右"));

        let patch = source_patch_mate_key("face.0", "panel:左", u32::MAX);
        assert!(patch.starts_with("patch.src.v1."));
        assert_eq!(patch, source_patch_mate_key("face.0", "panel:左", u32::MAX));

        let trunk = trunk_mate_key("panel.左", 0, "panel-右", u32::MAX);
        assert!(trunk.starts_with("trunk.v1."));
        assert_eq!(trunk, trunk_mate_key("panel.左", 0, "panel-右", u32::MAX));

        let drop = target_patch_mate_key("panel.右", "face:1", 0);
        assert!(drop.starts_with("drop.dst.v1."));
        assert_eq!(drop, target_patch_mate_key("panel.右", "face:1", 0));

        let nvlink = nvlink_mate_key("gpu-0", "switch.0");
        assert!(nvlink.starts_with("nvlink-v1."));
        assert_eq!(nvlink, nvlink_mate_key("gpu-0", "switch.0"));
    }

    #[test]
    fn opposite_panel_side() {
        assert_eq!(PanelSide::Front.opposite(), PanelSide::Back);
        assert_eq!(PanelSide::Back.opposite(), PanelSide::Front);
    }
}
