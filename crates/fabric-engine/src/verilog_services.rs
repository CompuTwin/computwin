//! Configured service capacities and nonhardware HDL relations.
//! Captured endpoints provide producer consistency, not independent HDL refinement.
use crate::verilog_internal::{Aliases, ComponentLookup, Endpoint, HierarchyLookup};
use anyhow::{ensure, Context, Result};
use fabric_model::internal_topology as native;
#[cfg(test)]
use fabric_model::FabricDef;
use fabric_verilog::specification::BoundSpecification;
use fabric_verilog::{
    identity::{escape, HierarchyPath},
    specification::{ComponentKind, ParameterValue, ServiceScope, Unit},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Exact captured relation endpoints and typed hierarchy used by source-free admission.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceBindings {
    paths: BTreeMap<String, HierarchyPath>,
    parameters: BTreeMap<String, BTreeMap<String, ParameterValue>>,
    relations: BTreeMap<String, RelationBinding>,
}
impl ServiceBindings {
    /// The typed paths and relations of a world that is not the whole design (the placements of
    /// the term track that carry services): what `fabric_part` reads.
    pub(crate) fn world(
        paths: BTreeMap<String, HierarchyPath>,
        relations: BTreeMap<String, RelationBinding>,
    ) -> Self {
        Self {
            paths,
            parameters: BTreeMap::new(),
            relations,
        }
    }

    /// Place exact child facts below their canonical prefix. The caller supplies
    /// the complete hierarchy, including parts with no service of their own.
    pub(crate) fn append_placed_facts(&mut self, prefix: &str, child: &Self) {
        let at = |path: &str| {
            if path.is_empty() {
                prefix.to_owned()
            } else {
                format!("{prefix}/{path}")
            }
        };
        self.parameters.extend(
            child
                .parameters
                .iter()
                .map(|(path, facts)| (at(path), facts.clone())),
        );
        self.relations
            .extend(child.relations.iter().map(|(path, binding)| {
                let endpoint = |(owner, terminal): &Endpoint| (at(owner), terminal.clone());
                (
                    at(path),
                    RelationBinding {
                        from: endpoint(&binding.from),
                        to: endpoint(&binding.to),
                    },
                )
            }));
    }

    /// The same world with the typed parameters of the parts that state service resources.
    pub(crate) fn with_parameters(
        mut self,
        parameters: BTreeMap<String, BTreeMap<String, ParameterValue>>,
    ) -> Self {
        self.parameters = parameters;
        self
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RelationBinding {
    pub(crate) from: Endpoint,
    pub(crate) to: Endpoint,
}
/// Whether a component authors anything this module reads (the per-component part of `active`).
pub(crate) fn authors(b: &BoundSpecification) -> bool {
    let s = &b.specification;
    !b.service_resources.is_empty()
        || !s.service_resources.is_empty()
        || s.service_link.is_some()
        || !s.fabric_service_resources.is_empty()
        || s.pcie.is_some()
}
#[cfg(test)]
fn active(components: &dyn ComponentLookup) -> bool {
    components.iter().any(|(_, bound)| authors(bound))
}

/// The resolved service resources of one component, with the checks the flat projection makes of
/// each (RT-ARCH-814 4b.5d): positive or unknown, and the captured capacity of the binding.
/// `parameters` are the typed parameters of the component's module. Shared by both tracks.
pub(crate) fn resolve_resources(
    bound: &BoundSpecification,
    parameters: &BTreeMap<String, ParameterValue>,
) -> Result<Vec<native::ServiceResource>> {
    let spec = &bound.specification;
    ensure!(
        bound.service_resources.len() == spec.service_resources.len(),
        "service bound capacity membership mismatch"
    );
    let mut resources = Vec::new();
    for resource in &spec.service_resources {
        let value = resource.capacity.value.resolve(parameters)?;
        ensure!(
            value != Some(0),
            "service capacity must be positive or unknown"
        );
        let captured = bound
            .service_resources
            .get(&resource.id)
            .context("missing bound service capacity")?;
        ensure!(
            captured.unit == Unit::BytesPerSecond && captured.value == value,
            "service capacity differs from captured specification and parameters"
        );
        resources.push(native::ServiceResource {
            id: resource.id.clone(),
            capacity_bytes_per_second: value,
        });
    }
    Ok(resources)
}

/// A component's PCIe facts must agree with its PCIe terminal modes. Shared by both tracks.
pub(crate) fn check_pcie(bound: &BoundSpecification) -> Result<()> {
    let Some(pcie) = &bound.specification.pcie else {
        return Ok(());
    };
    for mode in bound
        .modes
        .values()
        .filter(|m| m.protocol == fabric_verilog::specification::Protocol::Pcie)
    {
        ensure!(
            pcie.generation
                .zip(mode.generation)
                .is_none_or(|(a, b)| a == b)
                && pcie
                    .lanes
                    .map(u64::from)
                    .zip(mode.lanes)
                    .is_none_or(|(a, b)| a == b),
            "component PCIe facts contradict terminal mode"
        );
    }
    Ok(())
}
fn ancestor<'a>(
    paths: &'a dyn HierarchyLookup,
    components: &dyn ComponentLookup,
    child: &str,
    kinds: &[ComponentKind],
) -> Result<&'a str> {
    ensure!(paths.has_path(child), "service missing typed child path");
    if let Some(path) = paths.parent_of(child, &|name| {
        components
            .get(name)
            .is_some_and(|b| kinds.contains(&b.specification.kind))
    }) {
        return Ok(path);
    }
    anyhow::bail!("service {child} has no explicit typed resource owner")
}
fn descendant(paths: &dyn HierarchyLookup, owner: &str, child: &str) -> Result<()> {
    let parent = paths
        .typed_entry(owner)
        .context("missing service owner path")?
        .1;
    let path = paths
        .typed_entry(child)
        .context("missing service endpoint path")?
        .1;
    ensure!(
        path.0.starts_with(&parent.0) && path.0.len() > parent.0.len(),
        "service endpoint is outside typed resource owner"
    );
    Ok(())
}
fn relative(paths: &dyn HierarchyLookup, owner: &str, child: &str) -> Result<String> {
    descendant(paths, owner, child)?;
    paths.relative_to(owner, child)
}
fn resource_refs(ids: &[String], available: &[native::ServiceResource]) -> Result<()> {
    let unique: BTreeSet<_> = ids.iter().collect();
    ensure!(
        unique.len() == ids.len(),
        "duplicate service resource incidence on one stage"
    );
    for id in ids {
        ensure!(
            available.iter().any(|r| &r.id == id),
            "unknown owner-local service resource {id}"
        );
    }
    Ok(())
}
fn external_endpoint(
    context: &ServiceBindings,
    components: &dyn ComponentLookup,
    endpoint: &Endpoint,
) -> Result<String> {
    let bound = components
        .get(&endpoint.0)
        .context("service endpoint has no component")?;
    ensure!(
        bound.specification.kind.is_device(),
        "fabric service endpoint requires a real device terminal"
    );
    ensure!(
        context.paths.contains_key(&endpoint.0)
            && bound
                .specification
                .terminals
                .iter()
                .any(|t| t.id == endpoint.1 && t.logical_index.is_some()),
        "fabric service endpoint has no exact terminal"
    );
    Ok(format!("{}/{}", endpoint.0, escape(&endpoint.1)))
}
#[cfg(test)]
#[derive(Default)]
struct Projection {
    resources: BTreeMap<String, Vec<native::ServiceResource>>,
    links: BTreeMap<String, Vec<native::TopologyLink>>,
    fabric: native::FabricServices,
    cables: BTreeMap<String, Vec<String>>,
    pcie: BTreeMap<(String, String), native::PcieFacts>,
}
#[cfg(test)]
fn projection(
    context: &ServiceBindings,
    components: &dyn ComponentLookup,
    connections: &[fabric_model::ConnectionDef],
) -> Result<Projection> {
    if !active(components) {
        ensure!(
            context.paths.is_empty()
                && context.parameters.is_empty()
                && context.relations.is_empty(),
            "unexpected service evidence without service authoring"
        );
        return Ok(Projection::default());
    }
    ensure!(
        context
            .paths
            .keys()
            .map(String::as_str)
            .eq(components.iter().map(|(path, _)| path)),
        "service typed component membership mismatch"
    );
    for (key, path) in &context.paths {
        ensure!(
            path.canonical() == *key,
            "service typed path identity mismatch"
        );
    }
    let expected_parameters: BTreeSet<_> = components
        .iter()
        .filter(|(_, b)| !b.specification.service_resources.is_empty())
        .map(|(p, _)| p)
        .collect();
    ensure!(
        context
            .parameters
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
            == expected_parameters,
        "service parameter owner membership mismatch"
    );
    let expected_relations: BTreeSet<_> = components
        .iter()
        .filter(|(_, b)| b.specification.service_link.is_some())
        .map(|(p, _)| p)
        .collect();
    ensure!(
        context
            .relations
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
            == expected_relations,
        "service relation membership mismatch"
    );
    let mut out = Projection::default();
    let mut datacenters = Vec::new();
    for (path, bound) in components.iter() {
        let spec = &bound.specification;
        spec.validate()?;
        let resources = resolve_resources(
            bound,
            context.parameters.get(path).unwrap_or(&BTreeMap::new()),
        )?;
        if spec.kind == ComponentKind::Datacenter {
            datacenters.push((path.to_owned(), resources));
        } else if spec.kind.is_device() {
            out.resources.insert(path.to_owned(), resources);
        }
        if let Some(pcie) = &spec.pcie {
            check_pcie(bound)?;
            let owner = ancestor(
                &context.paths,
                components,
                path,
                &[ComponentKind::Computer, ComponentKind::Switch],
            )?;
            out.pcie.insert(
                (owner.into(), relative(&context.paths, owner, path)?),
                pcie.clone(),
            );
        }
    }
    for (path, binding) in &context.relations {
        let spec = components[path]
            .specification
            .service_link
            .as_ref()
            .unwrap();
        if spec.scope != ServiceScope::Device {
            continue;
        }
        let owner = relation_owner(&context.paths, components, path, binding, spec.scope)?;
        let resources = out
            .resources
            .get(owner)
            .context("missing service device resource owner")?;
        out.links.entry(owner.into()).or_default().push(device_link(
            &context.paths,
            components,
            owner,
            path,
            binding,
            resources,
        )?);
    }
    let (fabric, cables) = fabric_part(context, components, connections, &datacenters)?;
    out.fabric = fabric;
    out.cables = cables;
    Ok(out)
}

/// The fabric services of a world: the resources of the datacenters (in path order), the transits
/// of the datacenter-scope relations of `context` and the cables annotated with resources. Both
/// tracks call it (RT-ARCH-814 4b.5d); the term track gives it the placements that carry services
/// and nothing else.
pub(crate) fn fabric_part(
    context: &ServiceBindings,
    components: &dyn ComponentLookup,
    connections: &[fabric_model::ConnectionDef],
    datacenters: &[(String, Vec<native::ServiceResource>)],
) -> Result<(native::FabricServices, BTreeMap<String, Vec<String>>)> {
    let mut fabric = native::FabricServices::default();
    let mut cables = BTreeMap::new();
    let mut fabric_owners = BTreeMap::new();
    for (path, resources) in datacenters {
        for resource in resources {
            ensure!(
                fabric_owners
                    .insert(resource.id.clone(), path.clone())
                    .is_none(),
                "ambiguous global fabric service resource identity"
            );
        }
        fabric.resources.extend(resources.iter().cloned());
    }
    for (path, binding) in &context.relations {
        let spec = components[path]
            .specification
            .service_link
            .as_ref()
            .context("a relation has a service link specification")?;
        if spec.scope != ServiceScope::FabricTransit {
            continue;
        }
        let owner = relation_owner(&context.paths, components, path, binding, spec.scope)?;
        fabric.transits.push(fabric_transit(
            context,
            components,
            owner,
            path,
            binding,
            &fabric.resources,
            &fabric_owners,
        )?);
    }
    for (path, bound) in components.iter() {
        let resources = &bound.specification.fabric_service_resources;
        if resources.is_empty() {
            continue;
        }
        let (link, identity) = annotated_cable(
            context,
            components,
            path,
            resources,
            &fabric.resources,
            &fabric_owners,
            connections,
        )?;
        fabric.links.push(link);
        cables.insert(identity, resources.clone());
    }
    Ok((fabric, cables))
}

/// The owner of a relation (the nearest enclosing device, or datacenter for a transit), after the
/// duplicate-endpoint check and the checks of its two endpoints against that owner. Both tracks
/// call it (RT-ARCH-814 4b.5d).
pub(crate) fn relation_owner<'a>(
    paths: &'a dyn HierarchyLookup,
    components: &dyn ComponentLookup,
    path: &str,
    binding: &RelationBinding,
    scope: ServiceScope,
) -> Result<&'a str> {
    ensure!(
        binding.from != binding.to,
        "service relation has duplicate endpoints"
    );
    let owner = ancestor(
        paths,
        components,
        path,
        match scope {
            ServiceScope::Device => &[ComponentKind::Computer, ComponentKind::Switch],
            ServiceScope::FabricTransit => &[ComponentKind::Datacenter],
        },
    )?;
    for ep in [&binding.from, &binding.to] {
        descendant(paths, owner, &ep.0)?;
        let endpoint = components
            .get(&ep.0)
            .context("unknown service endpoint component")?;
        ensure!(
            endpoint
                .specification
                .terminals
                .iter()
                .any(|t| t.id == ep.1),
            "unknown service endpoint terminal"
        );
    }
    Ok(owner)
}

/// The topology link of a device-scope relation owned by `owner`, whose resources are `resources`.
pub(crate) fn device_link(
    paths: &dyn HierarchyLookup,
    components: &dyn ComponentLookup,
    owner: &str,
    path: &str,
    binding: &RelationBinding,
    resources: &[native::ServiceResource],
) -> Result<native::TopologyLink> {
    let spec = components[path]
        .specification
        .service_link
        .as_ref()
        .context("a relation has a service link specification")?;
    resource_refs(&spec.resources, resources)?;
    for ep in [&binding.from, &binding.to] {
        ensure!(
            crate::verilog_internal::kind(components[&ep.0].specification.kind, false).is_some()
                && components[&ep.0].specification.kind != ComponentKind::InternalLink,
            "service device relation requires explicit component terminals"
        );
        ensure!(
            ancestor(
                paths,
                components,
                &ep.0,
                &[ComponentKind::Computer, ComponentKind::Switch]
            )? == owner,
            "service relation crosses device resource owners"
        );
    }
    Ok(native::TopologyLink {
        id: spec.id.clone().unwrap_or(relative(paths, owner, path)?),
        from: native::TopologyEndpoint {
            component: relative(paths, owner, &binding.from.0)?,
            port: Some(binding.from.1.clone()),
        },
        to: native::TopologyEndpoint {
            component: relative(paths, owner, &binding.to.0)?,
            port: Some(binding.to.1.clone()),
        },
        medium: spec
            .medium
            .clone()
            .context("device service medium missing")?,
        bidirectional: spec.bidirectional,
        resources: spec.resources.clone(),
    })
}

/// The fabric transit of a datacenter-scope relation.
pub(crate) fn fabric_transit(
    context: &ServiceBindings,
    components: &dyn ComponentLookup,
    owner: &str,
    path: &str,
    binding: &RelationBinding,
    fabric_resources: &[native::ServiceResource],
    fabric_owners: &BTreeMap<String, String>,
) -> Result<native::FabricTransit> {
    let spec = components[path]
        .specification
        .service_link
        .as_ref()
        .context("a relation has a service link specification")?;
    resource_refs(&spec.resources, fabric_resources)?;
    for id in &spec.resources {
        ensure!(
            fabric_owners[id] == owner,
            "fabric transit references another resource owner"
        );
    }
    ensure!(
        binding.from.0 == binding.to.0
            && components[&binding.from.0].specification.kind == ComponentKind::Switch,
        "fabric transit requires distinct terminals on one switch"
    );
    Ok(native::FabricTransit {
        id: spec
            .id
            .clone()
            .unwrap_or(relative(&context.paths, owner, path)?),
        from_port: external_endpoint(context, components, &binding.from)?,
        to_port: external_endpoint(context, components, &binding.to)?,
        bidirectional: spec.bidirectional,
        resources: spec.resources.clone(),
    })
}

/// The fabric link a cable annotated with service resources stands for, and the canonical
/// identity of its one route.
pub(crate) fn annotated_cable(
    context: &ServiceBindings,
    components: &dyn ComponentLookup,
    path: &str,
    resources: &[String],
    fabric_resources: &[native::ServiceResource],
    fabric_owners: &BTreeMap<String, String>,
    connections: &[fabric_model::ConnectionDef],
) -> Result<(native::FabricLinkServices, String)> {
    let owner = ancestor(
        &context.paths,
        components,
        path,
        &[ComponentKind::Datacenter],
    )?;
    resource_refs(resources, fabric_resources)?;
    for id in resources {
        ensure!(
            fabric_owners[id] == owner,
            "physical cable references another service resource owner"
        );
    }
    let routes: Vec<_> = connections
        .iter()
        .filter(|c| c.segment_cable_ids.iter().any(|id| id == path))
        .collect();
    ensure!(
        routes.len() == 1,
        "service cable requires one exact physical route"
    );
    let route = routes[0];
    ensure!(
        route.segment_cable_ids == vec![path.to_owned()],
        "service annotations on passive segments are unsupported"
    );
    for port in [&route.src_path, &route.dst_path] {
        let endpoint_owner = components
            .iter()
            .find_map(|(path, bound)| {
                let terminal = port.strip_prefix(&format!("{path}/"))?;
                bound
                    .specification
                    .terminals
                    .iter()
                    .any(|t| escape(&t.id) == terminal)
                    .then_some(path)
            })
            .context("service cable endpoint has no exact device")?;
        descendant(&context.paths, owner, endpoint_owner)?;
    }
    Ok((
        native::FabricLinkServices {
            from_port: route.src_path.clone(),
            to_port: route.dst_path.clone(),
            resources: resources.to_vec(),
        },
        route.canonical_cable_identity(),
    ))
}

/// The two endpoints of a relation: the one real terminal each of its terminals meets on its net
/// (a transit's through the outer device port that exports it). `attachments` are canonical.
pub(crate) fn relation_ends(
    path: &str,
    spec: &fabric_verilog::specification::ServiceLinkSpecification,
    components: &dyn ComponentLookup,
    attachments: &crate::verilog::AttachmentPeers<'_>,
    terminal_nets: &dyn crate::verilog_internal::TerminalNetLookup,
    external: &Aliases,
) -> Result<RelationBinding> {
    let peer = |terminal: &str| -> Result<Endpoint> {
        let net = terminal_nets
            .net_of(&(path.to_owned(), terminal.into()))
            .context("service relation lacks exact HDL terminal")?;
        let attached = attachments.on(net)?;
        let peers: Vec<_> = attached
            .iter()
            .filter(|a| {
                !matches!(
                    components[&a.owner].specification.kind,
                    ComponentKind::Cable | ComponentKind::InternalLink | ComponentKind::ServiceLink
                )
            })
            .collect();
        ensure!(
            peers.len() == 1,
            "service relation endpoint must select exactly one real terminal"
        );
        let ep = (peers[0].owner.clone(), peers[0].terminal.clone());
        Ok(if spec.scope == ServiceScope::FabricTransit {
            external.get(&ep).cloned().unwrap_or(ep)
        } else {
            ep
        })
    };
    Ok(RelationBinding {
        from: peer(&spec.from_terminal)?,
        to: peer(&spec.to_terminal)?,
    })
}

/// The device-scope links of the owners one universe holds (RT-ARCH-814 4b.5d): the relations of
/// the service links among `components`, in path order, each resolved on the nets of the universe
/// exactly as the flat lowering resolves it. `paths` are the typed paths of the universe's cells
/// and `owned` says whether an owner is one the caller keeps. A relation whose nearest enclosing
/// device is not among `components` belongs to a device above the universe and is left to it.
pub(crate) fn universe_links(
    paths: &dyn HierarchyLookup,
    components: &dyn ComponentLookup,
    attachments: &crate::verilog::AttachmentPeers<'_>,
    terminal_nets: &dyn crate::verilog_internal::TerminalNetLookup,
    owned: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, Vec<native::TopologyLink>>> {
    let mut out: BTreeMap<String, Vec<native::TopologyLink>> = BTreeMap::new();
    let none = Aliases::default();
    for (path, bound) in components.iter() {
        let Some(spec) = &bound.specification.service_link else {
            continue;
        };
        if spec.scope != ServiceScope::Device {
            continue;
        }
        let Ok(owner) = ancestor(
            paths,
            components,
            path,
            &[ComponentKind::Computer, ComponentKind::Switch],
        ) else {
            continue;
        };
        if !owned(owner) {
            continue;
        }
        let binding = relation_ends(path, spec, components, attachments, terminal_nets, &none)?;
        let owner = relation_owner(paths, components, path, &binding, spec.scope)?;
        let available: Vec<native::ServiceResource> = components[owner]
            .specification
            .service_resources
            .iter()
            .map(|r| native::ServiceResource {
                id: r.id.clone(),
                capacity_bytes_per_second: None,
            })
            .collect();
        out.entry(owner.to_owned()).or_default().push(device_link(
            paths, components, owner, path, &binding, &available,
        )?);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) fn validate(
    context: &ServiceBindings,
    components: &dyn ComponentLookup,
    fabric: &FabricDef,
) -> Result<()> {
    validate_with_projection(
        context,
        components,
        &fabric_model::nvlink_projection::NvlinkProjectionContext::new(fabric),
    )
}

#[cfg(test)]
pub(crate) fn validate_with_projection(
    context: &ServiceBindings,
    components: &dyn ComponentLookup,
    projection_context: &fabric_model::nvlink_projection::NvlinkProjectionContext<'_>,
) -> Result<()> {
    let fabric = projection_context.fabric();
    let expected = projection(context, components, &fabric.connections)?;
    let Some(view) = &fabric.internal_topology else {
        ensure!(!active(components), "missing service topology");
        return Ok(());
    };
    // Service facts are the only thing this reads from the topology. With none authored and no
    // instance carrying a resource, the topology was already validated where it was built or
    // decoded, so do not prepare it again (RT-ARCH-760).
    if active(components)
        || !view.fabric.resources.is_empty()
        || view
            .instances
            .iter()
            .any(|i| !i.topology.resources.is_empty())
    {
        projection_context
            .ensure_valid_topology()
            .map_err(anyhow::Error::msg)?;
    }
    ensure!(
        serde_json::to_value(&view.fabric)? == serde_json::to_value(&expected.fabric)?,
        "persisted fabric service projection differs from authoring"
    );
    for instance in &view.instances {
        ensure!(
            instance.topology.resources
                == expected
                    .resources
                    .get(&instance.owner_path)
                    .cloned()
                    .unwrap_or_default(),
            "persisted device service capacities differ from authoring"
        );
        let links = expected
            .links
            .get(&instance.owner_path)
            .cloned()
            .unwrap_or_default();
        for link in &links {
            ensure!(
                instance
                    .topology
                    .links
                    .iter()
                    .filter(|actual| *actual == link)
                    .count()
                    == 1,
                "persisted service relation differs from captured endpoints"
            );
        }
        for link in &instance.topology.links {
            ensure!(
                link.resources.is_empty() || links.contains(link),
                "unaccounted service incidence"
            );
        }
    }
    for owner in expected.links.keys().chain(
        expected
            .resources
            .iter()
            .filter(|(_, r)| !r.is_empty())
            .map(|(p, _)| p),
    ) {
        ensure!(
            view.instances.iter().any(|i| &i.owner_path == owner),
            "missing service owner topology"
        );
    }
    for ((owner, id), pcie) in expected.pcie {
        let component = view
            .instances
            .iter()
            .find(|i| i.owner_path == owner)
            .and_then(|i| i.topology.components.iter().find(|c| c.id == id))
            .context("missing component PCIe owner")?;
        ensure!(
            component.pcie.as_ref() == Some(&pcie),
            "persisted component PCIe facts differ from authoring"
        );
    }
    for link in &view.fabric_links {
        ensure!(
            link.resources == expected.cables.get(&link.id).cloned().unwrap_or_default(),
            "persisted cable service incidence differs from authoring"
        );
    }
    Ok(())
}

#[cfg(test)]
mod reuse_tests {
    use super::*;
    use crate::verilog::BoundComponents;
    use fabric_model::nvlink_projection::NvlinkProjectionContext;

    #[test]
    fn service_evidence_error_precedes_topology_error() {
        let mut fabric = FabricDef::new("service-order");
        let mut topology = native::InternalTopologyView::default();
        topology.instances.push(
            serde_json::from_value(serde_json::json!({
                "owner_path": "missing-owner", "template": "",
                "topology": {"components": [], "links": []}, "bindings": []
            }))
            .unwrap(),
        );
        fabric.internal_topology = Some(topology);
        assert!(fabric.validate_internal_topology().is_err());
        let mut evidence = ServiceBindings::default();
        evidence
            .parameters
            .insert("unexpected".into(), BTreeMap::new());
        let components = BoundComponents::new();
        let expected = "unexpected service evidence without service authoring";
        assert_eq!(
            validate(&evidence, &components, &fabric)
                .unwrap_err()
                .to_string(),
            expected
        );
        let context = NvlinkProjectionContext::new(&fabric);
        assert_eq!(
            validate_with_projection(&evidence, &components, &context)
                .unwrap_err()
                .to_string(),
            expected
        );
    }

    #[test]
    fn cached_topology_does_not_skip_persisted_service_comparison() {
        let mut fabric = FabricDef::new("service-comparison");
        let mut topology = native::InternalTopologyView::default();
        topology.fabric.resources.push(native::ServiceResource {
            id: "unclaimed".into(),
            capacity_bytes_per_second: Some(1),
        });
        fabric.internal_topology = Some(topology);
        let context = NvlinkProjectionContext::new(&fabric);
        context.checked_topology().unwrap();
        assert_eq!(
            validate_with_projection(
                &ServiceBindings::default(),
                &BoundComponents::new(),
                &context
            )
            .unwrap_err()
            .to_string(),
            "persisted fabric service projection differs from authoring"
        );
    }

    #[test]
    fn cached_topology_does_not_admit_forged_service_evidence() {
        let mut fabric = FabricDef::new("service-reuse");
        fabric.internal_topology = Some(Default::default());
        let context = NvlinkProjectionContext::new(&fabric);
        context.checked_topology().unwrap();
        let components = BoundComponents::new();
        let mut evidence = ServiceBindings::default();
        validate_with_projection(&evidence, &components, &context).unwrap();
        evidence
            .parameters
            .insert("unexpected".into(), BTreeMap::new());
        assert_eq!(
            validate_with_projection(&evidence, &components, &context)
                .unwrap_err()
                .to_string(),
            "unexpected service evidence without service authoring"
        );
    }

    fn fabric_with_unprepared_instance() -> FabricDef {
        let mut fabric = FabricDef::new("services-inactive");
        let mut topology = native::InternalTopologyView::default();
        // The topology check rejects this instance (no template), so a preparation would fail
        // and be counted; an early return does neither.
        topology.instances.push(
            serde_json::from_value(serde_json::json!({
                "owner_path": "missing-owner", "template": "",
                "topology": {"components": [], "links": []}, "bindings": []
            }))
            .unwrap(),
        );
        fabric.internal_topology = Some(topology);
        fabric
    }

    /// RT-ARCH-760: with no service authored and no resource on the topology, validating the
    /// services does not prepare the whole internal topology.
    #[test]
    fn inactive_service_validation_does_not_prepare_the_topology() {
        use fabric_model::internal_topology::topology_preparations;
        let fabric = fabric_with_unprepared_instance();
        assert!(fabric.validate_internal_topology().is_err());
        let before = topology_preparations();
        let context = NvlinkProjectionContext::new(&fabric);
        validate_with_projection(
            &ServiceBindings::default(),
            &BoundComponents::new(),
            &context,
        )
        .unwrap();
        validate(
            &ServiceBindings::default(),
            &BoundComponents::new(),
            &fabric,
        )
        .unwrap();
        assert_eq!(topology_preparations(), before);
    }

    /// A topology that carries a service resource still gets its topology checked.
    #[test]
    fn a_service_resource_still_prepares_and_checks_the_topology() {
        use fabric_model::internal_topology::topology_preparations;
        let mut fabric = fabric_with_unprepared_instance();
        fabric
            .internal_topology
            .as_mut()
            .unwrap()
            .fabric
            .resources
            .push(native::ServiceResource {
                id: "unclaimed".into(),
                capacity_bytes_per_second: Some(1),
            });
        let before = topology_preparations();
        assert!(validate(
            &ServiceBindings::default(),
            &BoundComponents::new(),
            &fabric
        )
        .is_err());
        assert_eq!(topology_preparations(), before + 1);
    }
}
