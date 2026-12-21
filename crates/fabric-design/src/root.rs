//! Structural admission and discovered coverage; never a source-refinement witness.
use crate::{
    identity::HierarchyPath,
    ir::{declared_segments, Bits, ElaboratedDesign, Run},
};
use anyhow::{ensure, Context, Result};
use serde::{
    de::{self, MapAccess, SeqAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

/// The elaborated-root encoding; any other token is rejected.
pub const ROOT_FORMAT: &str = "computwin.elaborated-root.v1";

/// Independent checker obligations discovered from actual root constructs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StructuralCapability {
    HierarchicalInstances,
    GeneratedScopes,
    ParameterBindings,
    ScopedAttachments,
    ConstantBits,
    NamedNets,
    SpecificationReferences,
    CapturedAttributes,
}
/// Bounded input admission; caller-selected limits are not capability grants.
#[derive(Debug, Clone, Copy)]
pub struct RootLimits {
    pub max_bytes: usize,
    pub max_instances: usize,
    pub max_depth: usize,
}
impl Default for RootLimits {
    fn default() -> Self {
        Self {
            max_bytes: 256 * 1024 * 1024,
            // The captured instance rows bound reconstruction. Callers may impose a tighter limit.
            max_instances: usize::MAX,
            max_depth: 256,
        }
    }
}
/// Captured IR. Public fields remain untrusted data; no checked receipt is minted here.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StructuralRoot {
    pub format: String,
    pub design: ElaboratedDesign,
}
impl StructuralRoot {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        Self::decode_with_limits(bytes, RootLimits::default())
    }
    pub fn decode_with_limits(bytes: &[u8], limits: RootLimits) -> Result<Self> {
        ensure!(
            bytes.len() <= limits.max_bytes,
            "elaborated root byte limit exceeded"
        );
        let mut parser = serde_json::Deserializer::from_slice(bytes);
        let exact = ExactValue::deserialize(&mut parser)?;
        parser.end()?;
        let mut ignored = None;
        let root: Self = serde_ignored::deserialize(exact.0, |path| {
            if ignored.is_none() {
                ignored = Some(path.to_string());
            }
        })?;
        ensure!(
            ignored.is_none(),
            "unknown elaborated root field {}",
            ignored.unwrap_or_default()
        );
        root.validate_with_limits(limits)?;
        Ok(root)
    }
    pub fn validate(&self) -> Result<()> {
        self.validate_with_limits(RootLimits::default())
    }
    pub fn validate_with_limits(&self, limits: RootLimits) -> Result<()> {
        fabric_model::format_id::admit_format("elaborated root", &self.format, ROOT_FORMAT)
            .map_err(anyhow::Error::msg)?;
        let d = &self.design;
        ensure!(
            !d.top.is_empty() && d.modules.contains_key(&d.top),
            "missing root module"
        );
        ensure!(
            !d.evidence.profile.is_empty() && !d.evidence.tool_version.is_empty(),
            "missing frontend identity (not a replay attestation)"
        );
        ensure!(
            d.instances.len() <= limits.max_instances,
            "elaborated root instance limit exceeded"
        );
        for (name, value) in &d.evidence.parameters {
            ensure!(
                d.modules[&d.top].typed_parameters.get(name) == Some(value),
                "selected top parameter binding mismatch for {name}"
            );
        }
        let mut inputs = BTreeSet::new();
        for input in &d.evidence.inputs {
            ensure!(
                !input.path.as_os_str().is_empty() && inputs.insert(&input.path),
                "empty or duplicate captured input identity"
            );
            ensure!(
                input.sha256.len() == 64
                    && input
                        .sha256
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "invalid captured input digest"
            );
        }
        let bit = |bits: &Bits| -> Result<()> {
            for run in bits.runs() {
                if let Run::Constant { value, .. } = run {
                    ensure!(
                        matches!(value.as_str(), "0" | "1" | "x" | "z"),
                        "invalid structural constant"
                    );
                }
            }
            Ok(())
        };
        for (name, module) in &d.modules {
            ensure!(!name.is_empty(), "empty module identity");
            let original = module.original_name(name);
            let declaration = d
                .declarations
                .get(original)
                .with_context(|| format!("missing authored declaration for {original}"))?;
            ensure!(
                declaration.name == original,
                "authored declaration identity mismatch"
            );
            if let Some(id) = module.attributes.get("rt_spec") {
                ensure!(
                    id.as_str().is_some_and(|id| !id.is_empty()),
                    "invalid specification reference in {name}"
                );
            }
            for (port, shape) in &module.ports {
                ensure!(
                    !port.is_empty()
                        && matches!(shape.direction.as_str(), "input" | "output" | "inout"),
                    "invalid port direction/identity at {name}/{port}"
                );
                ensure!(
                    shape.upto <= 1 && !shape.bits.is_empty(),
                    "invalid ordered port shape at {name}/{port}"
                );
                bit(&shape.bits)?;
            }
            for (cell_name, cell) in &module.cells {
                ensure!(!cell_name.is_empty(), "empty instance identity");
                let child = d
                    .modules
                    .get(&cell.module_type)
                    .with_context(|| format!("foreign module {}", cell.module_type))?;
                for (port, bits) in &cell.connections {
                    let shape = child.ports.get(port).with_context(|| {
                        format!("foreign module port {name}/{cell_name}/{port}")
                    })?;
                    ensure!(
                        bits.is_empty() || bits.len() == shape.bits.len(),
                        "attachment width mismatch at {name}/{cell_name}/{port}"
                    );
                    bit(bits)?;
                }
                for (port, direction) in &cell.port_directions {
                    ensure!(
                        child
                            .ports
                            .get(port)
                            .is_some_and(|p| p.direction == *direction),
                        "attachment direction mismatch at {name}/{cell_name}/{port}"
                    );
                }
            }
            for net in module.netnames.values() {
                ensure!(net.upto <= 1 && net.signed <= 1, "invalid named net shape");
                bit(&net.bits)?;
            }
        }
        let mut actual = BTreeMap::new();
        let mut spellings = BTreeSet::new();
        for instance in &d.instances {
            ensure!(
                actual.insert(instance.path.clone(), instance).is_none(),
                "duplicate typed instance identity"
            );
            ensure!(
                spellings.insert(instance.path.canonical()),
                "colliding canonical instance identities"
            );
        }
        let mut expected_count = 0;
        let mut pending = vec![(
            d.top.clone(),
            HierarchyPath::default(),
            Vec::<String>::new(),
        )];
        while let Some((name, parent, mut ancestors)) = pending.pop() {
            ensure!(
                ancestors.len() <= limits.max_depth,
                "elaborated root depth limit exceeded"
            );
            ensure!(!ancestors.contains(&name), "recursive module hierarchy");
            ancestors.push(name.clone());
            let module = &d.modules[&name];
            let declaration = &d.declarations[module.original_name(&name)];
            for (local_name, cell) in &module.cells {
                expected_count += 1;
                ensure!(
                    expected_count <= limits.max_instances,
                    "elaborated root instance limit exceeded"
                );
                let segments = declared_segments(local_name, cell, declaration)?;
                let path = parent.joined(&segments);
                let instance = actual
                    .remove(&path)
                    .with_context(|| format!("missing exact instance {}", path.canonical()))?;
                let child = &d.modules[&cell.module_type];
                ensure!(
                    instance.parent == parent,
                    "instance parent mismatch at {}",
                    path.canonical()
                );
                ensure!(
                    instance.local_name == *local_name
                        && instance.module_type == cell.module_type
                        && instance.original_module == child.original_name(&cell.module_type),
                    "instance module binding mismatch at {}",
                    path.canonical()
                );
                ensure!(
                    instance.specification.as_deref() == child.specification_id(),
                    "instance specification mismatch at {}",
                    path.canonical()
                );
                ensure!(
                    instance.source
                        == cell
                            .attributes
                            .get("src")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                    "instance captured source label mismatch at {}",
                    path.canonical()
                );
                pending.push((cell.module_type.clone(), path, ancestors.clone()));
            }
        }
        ensure!(
            actual.is_empty(),
            "foreign instances not present in structural modules"
        );
        Ok(())
    }
    /// Discover required checker coverage from IR, never from a producer-supplied claim list.
    pub fn required_capabilities(&self) -> Result<BTreeSet<StructuralCapability>> {
        self.validate()?;
        use StructuralCapability::*;
        let mut out = BTreeSet::new();
        let d = &self.design;
        if !d.instances.is_empty() {
            out.insert(HierarchicalInstances);
        }
        if d.instances.iter().any(|i| {
            i.path
                .0
                .iter()
                .any(|p| matches!(p, crate::identity::PathSegment::Generate { .. }))
        }) {
            out.insert(GeneratedScopes);
        }
        if !d.evidence.parameters.is_empty() {
            out.insert(ParameterBindings);
        }
        for module in d.modules.values() {
            if !module.attributes.is_empty()
                || module.cells.values().any(|c| !c.attributes.is_empty())
                || module.netnames.values().any(|n| !n.attributes.is_empty())
            {
                out.insert(CapturedAttributes);
            }
            if !module.typed_parameters.is_empty() || !module.parameter_default_values.is_empty() {
                out.insert(ParameterBindings);
            }
            if module.specification_id().is_some() {
                out.insert(SpecificationReferences);
            }
            if !module.ports.is_empty() || module.cells.values().any(|c| !c.connections.is_empty())
            {
                out.insert(ScopedAttachments);
            }
            if !module.netnames.is_empty() {
                out.insert(NamedNets);
            }
            for cell in module.cells.values() {
                if !cell.parameters.is_empty() {
                    out.insert(ParameterBindings);
                }
            }
            let constants = module
                .ports
                .values()
                .map(|p| &p.bits)
                .chain(module.netnames.values().map(|n| &n.bits))
                .chain(module.cells.values().flat_map(|c| c.connections.values()))
                .any(|b| b.runs().iter().any(|r| matches!(r, Run::Constant { .. })));
            if constants {
                out.insert(ConstantBits);
            }
        }
        Ok(out)
    }
    /// Coverage gate utility only. Passing a set does not prove any refinement obligation.
    pub fn require_coverage(&self, supported: &BTreeSet<StructuralCapability>) -> Result<()> {
        let required = self.required_capabilities()?;
        let missing: Vec<_> = required.difference(supported).collect();
        ensure!(
            missing.is_empty(),
            "unsupported structural capabilities: {missing:?}"
        );
        Ok(())
    }
}
// Reject duplicate object keys before typed decoding; a last-writer-wins map is not a root.
pub(crate) struct ExactValue(Value);
impl<'de> Deserialize<'de> for ExactValue {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct ExactVisitor;
        impl<'de> Visitor<'de> for ExactVisitor {
            type Value = ExactValue;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("JSON with unique object keys")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<Self::Value, E> {
                Ok(ExactValue(v.into()))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<Self::Value, E> {
                Ok(ExactValue(v.into()))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<Self::Value, E> {
                Ok(ExactValue(v.into()))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<Self::Value, E> {
                serde_json::Number::from_f64(v)
                    .map(|n| ExactValue(Value::Number(n)))
                    .ok_or_else(|| E::custom("nonfinite JSON number"))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Self::Value, E> {
                Ok(ExactValue(v.into()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<Self::Value, E> {
                Ok(ExactValue(v.into()))
            }
            fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                Ok(ExactValue(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(v) = seq.next_element::<ExactValue>()? {
                    out.push(v.0);
                }
                Ok(ExactValue(Value::Array(out)))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut out = serde_json::Map::new();
                while let Some((key, value)) = map.next_entry::<String, ExactValue>()? {
                    if out.insert(key.clone(), value.0).is_some() {
                        return Err(de::Error::custom(format!("duplicate JSON key {key}")));
                    }
                }
                Ok(ExactValue(Value::Object(out)))
            }
        }
        d.deserialize_any(ExactVisitor)
    }
}
