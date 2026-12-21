use std::path::PathBuf;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|crates| crates.parent())
        .expect("fabric-engine must live under <workspace>/crates")
        .to_path_buf()
}

#[test]
fn engine_has_no_legacy_front_end_dependencies() {
    let root = workspace_root();
    let manifest = std::fs::read_to_string(root.join("crates/fabric-engine/Cargo.toml"))
        .expect("read fabric-engine manifest");
    for legacy in ["fabric-expand", "serde_yaml", "starlark"] {
        assert!(
            !manifest.contains(legacy),
            "fabric-engine must not depend on the legacy front end `{legacy}`"
        );
    }
    let features = parse_feature_table(&manifest);
    for legacy in [
        "fiddle-expansion",
        "z3-solver",
        "starlark-eval",
        "resolved-scope",
    ] {
        assert!(
            !features.contains_key(legacy),
            "legacy feature `{legacy}` must not exist"
        );
    }
}

#[test]
fn graphir_lowering_is_an_explicit_capability() {
    let root = workspace_root();
    let engine_manifest = std::fs::read_to_string(root.join("crates/fabric-engine/Cargo.toml"))
        .expect("read fabric-engine manifest");
    let engine_lib = std::fs::read_to_string(root.join("crates/fabric-engine/src/lib.rs"))
        .expect("read fabric-engine crate root");

    assert!(
        engine_manifest.contains("graph-lowering = [\"dep:fabric-graph\"]"),
        "GraphIR integration must be an explicit engine capability"
    );
    assert!(
        engine_manifest.contains(
            "fabric-graph = { path = \"../fabric-graph\", version = \"0.1.0\", optional = true }"
        ),
        "no-default engine builds must not pull GraphIR transitively"
    );
    let features = parse_feature_table(&engine_manifest);
    assert!(
        feature_closure(&features, std::iter::empty::<&str>()).is_empty(),
        "no-default engine builds must enable no capabilities"
    );

    // Parser-level oracle over the crate root: every item that names a
    // capability-owned module or crate must be compile-time gated by a
    // feature whose closure enables that capability. Grouped or split `use`
    // forms are both accepted; ungated or wrongly gated items are not.
    let lib = syn::parse_file(&engine_lib).expect("parse fabric-engine crate root");
    let src_dir = root.join("crates/fabric-engine/src");
    let mut exported = BTreeSet::new();
    for item in &lib.items {
        let (attrs, names) = match item {
            syn::Item::Mod(module) => {
                let mut names = BTreeSet::from([module.ident.to_string()]);
                let mut file = src_dir.join(format!("{}.rs", module.ident));
                if !file.exists() {
                    // A module that is a directory: its `mod.rs`.
                    file = src_dir.join(module.ident.to_string()).join("mod.rs");
                }
                if module.content.is_none() {
                    let source = std::fs::read_to_string(&file)
                        .unwrap_or_else(|err| panic!("read {}: {err}", file.display()));
                    let parsed = syn::parse_file(&source)
                        .unwrap_or_else(|err| panic!("parse {}: {err}", file.display()));
                    names.extend(non_test_idents(&parsed));
                }
                (&module.attrs, names)
            }
            syn::Item::Use(item_use) => {
                let mut collector = IdentCollector::default();
                collector.visit_item_use(item_use);
                if collector.idents.contains("graph_lowering") {
                    exported.extend(collector.idents.iter().cloned());
                }
                (&item_use.attrs, collector.idents)
            }
            _ => continue,
        };
        let gate = cfg_features(attrs);
        let enabled = feature_closure(&features, gate.iter().map(String::as_str));
        for (marker, capability) in CAPABILITY_MARKERS {
            if names.contains(*marker) {
                assert!(
                    enabled.contains(*capability),
                    "fabric-engine item {} references `{marker}` but is gated by {gate:?}, \
                     which does not enable `{capability}`; it must be absent (not a \
                     runtime-error shim) when the capability is disabled",
                    item_label(item)
                );
            }
        }
    }
    for required in [
        "lower_fabric_to_graph",
        "native_reachability_scope_contract",
    ] {
        assert!(
            exported.contains(required),
            "expected gated GraphIR re-export `{required}` in fabric-engine crate root"
        );
    }
}

/// Identifier that marks a dependency on a capability, and the Cargo feature
/// that must be enabled for any item naming it.
const CAPABILITY_MARKERS: &[(&str, &str)] = &[
    ("fabric_graph", "graph-lowering"),
    ("graph_lowering", "graph-lowering"),
    ("fabric_analysis", "dep:fabric-analysis"),
    ("fabric_verilog", "dep:fabric-verilog"),
];

use std::collections::{BTreeMap, BTreeSet};
use syn::visit::{self, Visit};

fn item_label(item: &syn::Item) -> String {
    match item {
        syn::Item::Mod(module) => format!("`mod {}`", module.ident),
        syn::Item::Use(_) => "`pub use ...`".to_string(),
        _ => "<item>".to_string(),
    }
}

/// Parse the single-line `name = ["a", "b"]` entries of the `[features]` table.
fn parse_feature_table(manifest: &str) -> BTreeMap<String, Vec<String>> {
    let mut table = BTreeMap::new();
    let mut in_features = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_features = line == "[features]";
            continue;
        }
        if !in_features || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, value) = line.split_once('=').expect("feature entry has `=`");
        let value = value.trim();
        assert!(
            value.starts_with('[') && value.ends_with(']'),
            "feature `{}` must be a single-line array for this oracle",
            name.trim()
        );
        let entries = value[1..value.len() - 1]
            .split(',')
            .map(|entry| entry.trim().trim_matches('"').to_string())
            .filter(|entry| !entry.is_empty())
            .collect();
        table.insert(name.trim().to_string(), entries);
    }
    assert!(
        table.contains_key("graph-lowering"),
        "manifest [features] parsed"
    );
    table
}

/// Transitive closure of enabled features and `dep:` activations. A
/// `dep:` activation also enables the implicit same-named dependency feature.
fn feature_closure<'a>(
    table: &BTreeMap<String, Vec<String>>,
    roots: impl IntoIterator<Item = &'a str>,
) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<String> = roots.into_iter().map(str::to_string).collect();
    while let Some(feature) = stack.pop() {
        if !seen.insert(feature.clone()) {
            continue;
        }
        if let Some(children) = table.get(&feature) {
            stack.extend(children.iter().cloned());
        }
    }
    seen
}

/// Features required by `#[cfg(feature = "x")]` / `#[cfg(all(feature = ..))]`.
/// `any`/`not` predicates contribute nothing, so they can never satisfy a gate.
fn cfg_features(attrs: &[syn::Attribute]) -> Vec<String> {
    fn walk(meta: &syn::Meta, out: &mut Vec<String>) {
        match meta {
            syn::Meta::NameValue(nv) if nv.path.is_ident("feature") => {
                if let syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(value),
                    ..
                }) = &nv.value
                {
                    out.push(value.value());
                }
            }
            syn::Meta::List(list) if list.path.is_ident("all") => {
                let nested = list
                    .parse_args_with(
                        syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
                    )
                    .expect("parse cfg(all(..))");
                for meta in &nested {
                    walk(meta, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("cfg")) {
        let meta: syn::Meta = attr.parse_args().expect("parse cfg predicate");
        walk(&meta, &mut out);
    }
    out
}

fn is_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr
                .parse_args::<syn::Meta>()
                .map(|meta| meta.path().is_ident("test"))
                .unwrap_or(false)
    })
}

/// Path/use-tree identifiers in a module, excluding `#[cfg(test)]` items
/// (tests link dev-dependencies, not the capability's optional dependency).
fn non_test_idents(file: &syn::File) -> BTreeSet<String> {
    let mut collector = IdentCollector::default();
    collector.visit_file(file);
    collector.idents
}

#[derive(Default)]
struct IdentCollector {
    idents: BTreeSet<String>,
}

impl<'ast> Visit<'ast> for IdentCollector {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        let attrs = match item {
            syn::Item::Fn(f) => &f.attrs,
            syn::Item::Mod(m) => &m.attrs,
            syn::Item::Impl(i) => &i.attrs,
            syn::Item::Use(u) => &u.attrs,
            syn::Item::Struct(s) => &s.attrs,
            syn::Item::Enum(e) => &e.attrs,
            syn::Item::Const(c) => &c.attrs,
            syn::Item::Static(s) => &s.attrs,
            syn::Item::Trait(t) => &t.attrs,
            syn::Item::Type(t) => &t.attrs,
            _ => return visit::visit_item(self, item),
        };
        if !is_cfg_test(attrs) {
            visit::visit_item(self, item);
        }
    }
    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        let attrs = match item {
            syn::ImplItem::Fn(f) => &f.attrs,
            syn::ImplItem::Const(c) => &c.attrs,
            syn::ImplItem::Type(t) => &t.attrs,
            _ => return visit::visit_impl_item(self, item),
        };
        if !is_cfg_test(attrs) {
            visit::visit_impl_item(self, item);
        }
    }
    fn visit_stmt(&mut self, stmt: &'ast syn::Stmt) {
        let skip = match stmt {
            syn::Stmt::Local(local) => is_cfg_test(&local.attrs),
            syn::Stmt::Expr(syn::Expr::Block(b), _) => is_cfg_test(&b.attrs),
            _ => false,
        };
        if !skip {
            visit::visit_stmt(self, stmt);
        }
    }
    fn visit_path_segment(&mut self, segment: &'ast syn::PathSegment) {
        self.idents.insert(segment.ident.to_string());
        visit::visit_path_segment(self, segment);
    }
    fn visit_use_path(&mut self, path: &'ast syn::UsePath) {
        self.idents.insert(path.ident.to_string());
        visit::visit_use_path(self, path);
    }
    fn visit_use_name(&mut self, name: &'ast syn::UseName) {
        self.idents.insert(name.ident.to_string());
    }
    fn visit_use_rename(&mut self, rename: &'ast syn::UseRename) {
        self.idents.insert(rename.ident.to_string());
    }
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        // Macro bodies are opaque to syn; scan their tokens for markers.
        for (marker, _) in CAPABILITY_MARKERS {
            if mac.tokens.to_string().contains(marker) {
                self.idents.insert((*marker).to_string());
            }
        }
        visit::visit_macro(self, mac);
    }
}

/// RT-ARCH-128 box 7: the Verilog frontend is a declared capability. The
/// checked-in inventory names the elaboration profile, the pinned elaborator,
/// the Tcl constraint profile and every registered constraint property with its
/// refinement coverage. Changing a pin, adding a property or granting checked
/// refinement without updating the inventory fails here.
#[cfg(feature = "verilog")]
#[test]
fn verilog_frontend_is_a_declared_capability_with_pinned_profile_and_property_registry() {
    use fabric_verilog::constraints::ConstraintProperty;
    let path = workspace_root().join("tools/verilog/frontend-capability.json");
    let inventory: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).expect("read frontend capability inventory"))
            .expect("frontend capability inventory is JSON");
    let keys: Vec<_> = inventory.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        [
            "commands",
            "constraint_profile",
            "constraint_properties",
            "elaborator",
            "entry_inputs",
            "format",
            "frontend",
            "persisted_reload",
            "profile",
            "project_format"
        ],
        "inventory fields are closed"
    );
    assert_eq!(inventory["format"], "computwin.frontend-capability.v1");
    assert_eq!(inventory["frontend"], "verilog");
    assert_eq!(inventory["profile"], fabric_verilog::elaborate::PROFILE);
    assert_eq!(
        inventory["elaborator"],
        serde_json::json!({
            "default": fabric_verilog::elaborate::NATIVE_TOOL_VERSION,
            "fallback": {"tool": "yosys", "runtime": "native", "version_prefix": fabric_verilog::elaborate::YOSYS_VERSION}
        })
    );
    assert_eq!(
        inventory["constraint_profile"],
        fabric_verilog::tcl_tool::TCL_PROFILE
    );
    let policy: serde_json::Value = serde_json::from_slice(
        &std::fs::read(workspace_root().join("deploy/diag/installed-verilog-policy.json"))
            .expect("read installed verilog policy"),
    )
    .expect("installed verilog policy is JSON");
    assert_eq!(policy["tcl_profile"], fabric_verilog::tcl_tool::TCL_PROFILE);
    assert_eq!(
        policy["evaluator_sha256"],
        fabric_verilog::tcl_tool::evaluator_sha256()
    );
    assert_eq!(
        policy["installation_manifest_sha256"],
        "da4e84f56ea6cce277f2db66133c9471cd7f8c6dc504767fd5d78305b6aedd1c"
    );
    // Exhaustive: a new property variant does not compile until it is listed.
    fn registered(property: ConstraintProperty) -> ConstraintProperty {
        use ConstraintProperty::*;
        match property {
            RackU
            | SiblingOrder
            | PositionMm
            | RotationDeg
            | ConnectorPositionMm
            | RoutePolicy
            | RouteSegments
            | Row
            | PhysicalPort
            | RequireRateBps
            | MinRateBps
            | BandwidthDownlinks
            | BandwidthUplinks
            | MaxOversubscription
            | BandwidthDownlinkCells
            | BandwidthUplinkCells
            | RequireMode
            | AllowedCableStock
            | MaxLengthMm
            | ReachabilityTerminals
            | ProveCableFailures
            | MaxHopCount
            | MaxLatencyPs
            | MaxLatencyPathSpreadPs
            | MaxLatencyPairSpreadPs
            | PowerMembers
            | MaxPowerMilliwatts
            | RequiredRoute
            | PlaneElements
            | PlaneFromDomain
            | ContractPlanes
            | ContractDisjoint
            | ContractAllowShared
            | ContractSeverity
            | ContractJudgeEndpointLocal
            | ContractMinPlanes
            | ContractMaxPlanesLost
            | ContractEndpoints
            | ContractFailureKinds
            | WiringFrom
            | WiringTo
            | WiringPattern
            | WiringMap
            | WiringPairs
            | WiringSeverity
            | PreferredMode
            | PreferredCableStock
            | AllowedDevices
            | PreferredDevice
            | PreferredRoute
            | PreferredPort
            | AllowedRackU
            | PreferredRackU
            | ReferenceDesignator
            | Placement
            | NoConnect
            | SwitchTier
            | OrientationAxes => property,
        }
    }
    let expected: Vec<_> = ConstraintProperty::ALL
        .into_iter()
        .map(registered)
        .map(|property| {
            let refinement =
                match fabric_trust::native_refinement::constraint_property_coverage(property) {
                    fabric_trust::native_refinement::RefinementCoverage::Checked => "checked",
                    fabric_trust::native_refinement::RefinementCoverage::Unsupported => {
                        "unsupported"
                    }
                    other => panic!(
                        "{} has unexpected property coverage {other:?}",
                        property.name()
                    ),
                };
            // RT-ARCH-128 box 4: every unrefined property names its recorded decision family.
            match fabric_trust::native_refinement::unsupported_property_decision(property) {
                Some(decision) => serde_json::json!({
                    "name": property.name(),
                    "refinement": refinement,
                    "decision": decision.family,
                }),
                None => serde_json::json!({"name": property.name(), "refinement": refinement}),
            }
        })
        .collect();
    let names: std::collections::BTreeSet<_> =
        ConstraintProperty::ALL.iter().map(|p| p.name()).collect();
    assert_eq!(
        names.len(),
        ConstraintProperty::ALL.len(),
        "registry names are unique"
    );
    for name in &names {
        assert_eq!(
            ConstraintProperty::parse(name).unwrap().name(),
            *name,
            "every registered name parses to itself"
        );
    }
    assert_eq!(
        inventory["constraint_properties"],
        serde_json::Value::Array(expected),
        "inventory must list every registered property, in registry order, with its refinement coverage"
    );
}
