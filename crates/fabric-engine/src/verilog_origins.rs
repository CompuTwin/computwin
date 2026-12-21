//! Source attribution is lowered while authored typed hierarchy is still available.
use anyhow::{ensure, Context, Result};
use fabric_model::{source_origins::*, FabricDef};
use fabric_verilog::{elaborate::ElaboratedDesign, identity::HierarchyPath};
use std::{collections::BTreeMap, path::Path};

/// The interned location index of a source string (`path:l.c-l.c`), adding the document and the
/// location on first sight. The flat lowering and the per-term replay intern through this one
/// function, so their first-seen order is the same code.
pub(crate) fn location(
    evidence: &fabric_verilog::elaborate::Evidence,
    root: &Path,
    source: &str,
    origins: &mut SourceOrigins,
) -> Result<Option<u32>> {
    location_with_labels(
        evidence,
        &fabric_verilog::project::SourceLabels::relative_to(root),
        source,
        origins,
    )
}

pub(crate) fn location_with_labels(
    evidence: &fabric_verilog::elaborate::Evidence,
    labels: &fabric_verilog::project::SourceLabels<'_>,
    source: &str,
    origins: &mut SourceOrigins,
) -> Result<Option<u32>> {
    location_in(source, origins, |path| {
        let input = evidence
            .inputs
            .iter()
            .find(|input| input.path == Path::new(path))
            .with_context(|| {
                format!("source origin document is outside captured producer inputs: {path}")
            })?;
        Ok(SourceDocument {
            path: labels
                .label(&input.path)
                .context("source origin cannot be represented as a project-relative path")?,
            sha256: input.sha256.clone(),
        })
    })
}

/// [`location`] with the document of a source path given by `document`: the flat lowering finds it
/// among the captured inputs, the replay from a stored model among the stored sources. The
/// interning (first-seen documents and locations) is this one function either way.
pub(crate) fn location_in(
    source: &str,
    origins: &mut SourceOrigins,
    document: impl FnOnce(&str) -> Result<SourceDocument>,
) -> Result<Option<u32>> {
    if source.is_empty() {
        return Ok(None);
    }
    let (path, range) = source
        .rsplit_once(':')
        .context("source origin has no location range")?;
    let document = document(path)?;
    let document_index = match origins.documents.iter().position(|item| *item == document) {
        Some(index) => index,
        None => {
            origins.documents.push(document);
            origins.documents.len() - 1
        }
    };
    let position = |text: &str| -> Result<(u32, u32)> {
        let (line, column) = text
            .split_once('.')
            .context("source origin has no line/column")?;
        Ok((line.parse()?, column.parse()?))
    };
    let (start, end) = range
        .split_once('-')
        .context("source origin has no end position")?;
    let (start_line, start_column) = position(start)?;
    let (end_line, end_column) = position(end)?;
    let location = SourceLocation {
        document: document_index.try_into()?,
        span: Some(SourceSpan {
            start_line,
            start_column,
            end_line,
            end_column,
        }),
    };
    let index = match origins.locations.iter().position(|item| *item == location) {
        Some(index) => index,
        None => {
            origins.locations.push(location);
            origins.locations.len() - 1
        }
    };
    Ok(Some(index.try_into()?))
}

pub(crate) fn lower(design: &ElaboratedDesign, root: &Path, fabric: &mut FabricDef) -> Result<()> {
    let instances: BTreeMap<_, _> = design
        .instances
        .iter()
        .map(|i| {
            #[cfg(test)]
            tests::visit_instance();
            (i.path.canonical(), i)
        })
        .collect();
    let mut origins = SourceOrigins::default();
    for path in fabric
        .switches
        .iter()
        .map(|d| &d.path)
        .chain(fabric.computes.iter().map(|d| &d.path))
        .chain(fabric.groups.iter().flat_map(|g| {
            g.switches
                .iter()
                .map(|d| &d.path)
                .chain(g.computes.iter().map(|d| &d.path))
        }))
    {
        if let Some(instance) = instances.get(path) {
            if let Some(index) = location(&design.evidence, root, &instance.source, &mut origins)? {
                origins.devices.insert(path.clone(), index);
            }
        }
    }
    for cable in fabric_cable_paths(fabric) {
        if origins.cables.contains_key(cable) {
            continue;
        }
        if let Some(instance) = instances.get(cable) {
            if let Some(index) = location(&design.evidence, root, &instance.source, &mut origins)? {
                origins.cables.insert(cable.clone(), index);
            }
        }
    }
    if let Some(topology) = &fabric.internal_topology {
        for owner in &topology.instances {
            let Some(owner_instance) = instances.get(&owner.owner_path) else {
                continue;
            };
            let prefix = &owner_instance.path.0;
            for component in &owner.topology.components {
                // Canonical segments escape literal separators. Reuse the full-path
                // index, but retain typed ancestry: equal spellings do not prove
                // that an Instance and an unindexed Generate segment are the same.
                let full_path = if owner.owner_path.is_empty() {
                    component.id.clone()
                } else {
                    fabric_model::internal_graph::component_path(&owner.owner_path, &component.id)
                };
                if let Some(instance) = instances.get(&full_path) {
                    #[cfg(test)]
                    tests::visit_instance();
                    let path = &instance.path.0;
                    if path.len() <= prefix.len()
                        || !path.starts_with(prefix)
                        || HierarchyPath(path[prefix.len()..].to_vec()).canonical() != component.id
                    {
                        continue;
                    }
                    if let Some(index) =
                        location(&design.evidence, root, &instance.source, &mut origins)?
                    {
                        origins
                            .components
                            .entry(owner.owner_path.clone())
                            .or_default()
                            .insert(component.id.clone(), index);
                    }
                }
            }
        }
    }
    if !origins.locations.is_empty() {
        origins
            .validate_fabric(fabric)
            .map_err(anyhow::Error::msg)?;
        ensure!(
            fabric.source_origins.is_none(),
            "source origins were already assigned"
        );
        fabric.source_origins = Some(origins);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::internal_topology::{
        InternalTopologyInstance, InternalTopologyView, TopologyTemplate,
    };
    use fabric_verilog::{
        elaborate::{Evidence, Instance},
        identity::PathSegment,
        project::InputDigest,
    };
    use std::cell::Cell;

    thread_local! {
        static INSTANCE_VISITS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn visit_instance() {
        INSTANCE_VISITS.with(|count| count.set(count.get() + 1));
    }

    fn named(name: &str) -> PathSegment {
        PathSegment::Instance { name: name.into() }
    }

    fn instance(path: Vec<PathSegment>, source: String) -> Instance {
        Instance {
            parent: HierarchyPath(path[..path.len().saturating_sub(1)].to_vec()),
            path: HierarchyPath(path),
            local_name: String::new(),
            module_type: "test".into(),
            original_module: "test".into(),
            specification: None,
            source,
        }
    }

    fn design(instances: Vec<Instance>) -> ElaboratedDesign {
        ElaboratedDesign {
            terms: None,
            top: "test".into(),
            modules: BTreeMap::new(),
            declarations: BTreeMap::new(),
            instances,
            evidence: Evidence {
                profile: String::new(),
                tool_version: String::new(),
                inputs: Vec::new(),
                parameters: BTreeMap::new(),
            },
        }
    }

    fn owner(path: &str, components: &[&str]) -> InternalTopologyInstance {
        InternalTopologyInstance {
            owner_path: path.into(),
            template: "test".into(),
            topology: TopologyTemplate {
                components: components
                    .iter()
                    .map(|id| {
                        serde_json::from_value(serde_json::json!({"id": id, "kind": "gpu"}))
                            .unwrap()
                    })
                    .collect(),
                ..Default::default()
            }
            .into(),
            bindings: Vec::new(),
            fabric_terminals: Vec::new(),
        }
    }

    fn fabric(owners: Vec<InternalTopologyInstance>) -> FabricDef {
        FabricDef {
            internal_topology: Some(InternalTopologyView {
                instances: owners,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    // Retain the original scan as an independent small-fixture selection oracle.
    fn scanned_origins(
        design: &ElaboratedDesign,
        root: &Path,
        fabric: &FabricDef,
    ) -> SourceOrigins {
        let instances: BTreeMap<_, _> = design
            .instances
            .iter()
            .map(|i| (i.path.canonical(), i))
            .collect();
        let mut origins = SourceOrigins::default();
        for owner in &fabric.internal_topology.as_ref().unwrap().instances {
            let Some(owner_instance) = instances.get(&owner.owner_path) else {
                continue;
            };
            let prefix = &owner_instance.path.0;
            let relative: BTreeMap<_, _> = design
                .instances
                .iter()
                .filter_map(|i| {
                    let path = &i.path.0;
                    (path.len() > prefix.len() && path.starts_with(prefix))
                        .then(|| (HierarchyPath(path[prefix.len()..].to_vec()).canonical(), i))
                })
                .collect();
            for component in &owner.topology.components {
                if let Some(i) = relative.get(&component.id) {
                    if let Some(index) =
                        location(&design.evidence, root, &i.source, &mut origins).unwrap()
                    {
                        origins
                            .components
                            .entry(owner.owner_path.clone())
                            .or_default()
                            .insert(component.id.clone(), index);
                    }
                }
            }
        }
        origins
    }

    #[test]
    fn component_origin_search_does_not_revisit_unrelated_instances_per_owner() {
        for (owners, unrelated) in [(1, 0), (8, 32), (32, 1024)] {
            let mut instances = Vec::new();
            let mut topology = Vec::new();
            for n in 0..owners {
                let name = format!("owner{n}");
                instances.push(instance(vec![named(&name)], String::new()));
                instances.push(instance(vec![named(&name), named("chip")], String::new()));
                topology.push(owner(&name, &["chip"]));
            }
            for n in 0..unrelated {
                instances.push(instance(
                    vec![named(&format!("unrelated{n}"))],
                    String::new(),
                ));
            }
            let design = design(instances);
            INSTANCE_VISITS.with(|count| count.set(0));
            lower(&design, Path::new("/tmp"), &mut fabric(topology)).unwrap();
            let visits = INSTANCE_VISITS.with(Cell::get);
            assert!(
                visits <= design.instances.len() + 2 * owners,
                "{owners} owners and {unrelated} unrelated instances required {visits} visits"
            );
        }
    }

    #[test]
    fn component_origins_preserve_typed_paths_and_first_encounter_order() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first.v");
        let second = root.path().join("second.v");
        std::fs::write(&first, "test").unwrap();
        std::fs::write(&second, "test").unwrap();
        let mut design = design(vec![
            instance(vec![], String::new()),
            instance(vec![named("rack")], String::new()),
            instance(vec![named("rack"), named("nested")], String::new()),
            instance(
                vec![
                    named("rack"),
                    PathSegment::Generate {
                        name: "row".into(),
                        index: Some(-2),
                    },
                    named("a/b[0]% é"),
                ],
                format!("{}:7.1-7.8", second.display()),
            ),
            instance(
                vec![named("rack"), named("nested"), named("chip")],
                format!("{}:3.1-3.4", first.display()),
            ),
            instance(vec![named("rack"), named("nosource")], String::new()),
            instance(
                vec![named("rack10"), named("decoy")],
                format!("{}:99.1-99.4", first.display()),
            ),
        ]);
        design.evidence.inputs = vec![
            InputDigest {
                path: first,
                sha256: "a".repeat(64),
            },
            InputDigest {
                path: second,
                sha256: "b".repeat(64),
            },
        ];
        let mut fabric = fabric(vec![
            owner(
                "rack",
                &[
                    "row[-2]/a%2Fb%5B0%5D%25%20%C3%A9",
                    "nested/chip",
                    "nosource",
                    "missing",
                    "decoy",
                    "",
                ],
            ),
            owner("rack/nested", &["chip"]),
            owner("", &["missing"]),
            owner("absent", &["chip"]),
        ]);
        let expected = scanned_origins(&design, root.path(), &fabric);
        lower(&design, root.path(), &mut fabric).unwrap();
        let actual = fabric.source_origins.unwrap();
        assert_eq!(
            serde_json::to_vec(&actual).unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
        assert_eq!(
            actual
                .documents
                .iter()
                .map(|d| d.path.as_str())
                .collect::<Vec<_>>(),
            ["second.v", "first.v"]
        );
        assert_eq!(
            actual
                .locations
                .iter()
                .map(|l| l.span.as_ref().unwrap().start_line)
                .collect::<Vec<_>>(),
            [7, 3]
        );
        assert_eq!(actual.components["rack/nested"]["chip"], 1);
        assert_eq!(actual.components["rack"].len(), 2);
        assert!(!actual.components.contains_key("absent"));
        assert!(!actual.components.contains_key(""));

        // Root-relative lookup still reaches the existing source-origin owner guard.
        let mut rooted = super::tests::fabric(vec![owner("", &["rack/nested/chip"])]);
        assert_eq!(
            lower(&design, root.path(), &mut rooted)
                .unwrap_err()
                .to_string(),
            "invalid source origin component owner"
        );
    }

    #[test]
    fn same_spelling_does_not_turn_a_different_typed_prefix_into_a_descendant() {
        let design = design(vec![
            instance(vec![named("rack")], String::new()),
            instance(
                vec![
                    PathSegment::Generate {
                        name: "rack".into(),
                        index: None,
                    },
                    named("chip"),
                ],
                "must-not-be-read".into(),
            ),
        ]);
        let mut fabric = fabric(vec![owner("rack", &["chip"])]);
        lower(&design, Path::new("/tmp"), &mut fabric).unwrap();
        assert!(fabric.source_origins.is_none());
    }
}
