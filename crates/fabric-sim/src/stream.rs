//! Deterministic staged streaming model over canonical materialized topology.
//!
//! This is an uncalibrated steady-state fluid simulation: stages pipeline, each
//! traversal consumes one service byte per payload byte, and active streams use
//! max-min fair rates. No startup latency, protocol overhead, queues or data I/O.
use fabric_model::{internal_topology::*, MaterializedView};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StreamEndpoint {
    Internal {
        owner_path: String,
        endpoint: TopologyEndpoint,
    },
    Fabric {
        port_path: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamStage {
    pub id: String,
    pub from: StreamEndpoint,
    pub to: StreamEndpoint,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamWorkload {
    pub id: String,
    pub payload_bytes: u64,
    pub stages: Vec<StreamStage>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    Service,
    UnmodeledLink,
}

/// Scope and identity are separate fields; display names never encode ownership.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct ResourceKey {
    pub owner_path: Option<String>,
    pub kind: ResourceKind,
    pub id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TraversalStep {
    pub owner_path: Option<String>,
    pub id: String,
    pub medium: String,
    pub from: StreamEndpoint,
    pub to: StreamEndpoint,
    pub resources: Vec<ResourceKey>,
}
#[derive(Debug, Clone, Serialize)]
pub struct StageTraversal {
    pub id: String,
    pub steps: Vec<TraversalStep>,
}
#[derive(Debug, Clone, Serialize)]
pub struct ResourceDemand {
    pub resource: ResourceKey,
    pub bytes_per_payload_byte: u64,
}
#[derive(Debug, Clone, Serialize)]
pub struct StreamEstimate {
    pub id: String,
    pub stages: Vec<StageTraversal>,
    pub demands: Vec<ResourceDemand>,
    /// None for the entire scenario if any required capacity is unknown.
    pub rate_bytes_per_second: Option<f64>,
    /// Individual-stream upper bound using known capacities only, ignoring contention.
    pub known_solo_upper_bound_bytes_per_second: Option<f64>,
    pub modeled_payload_seconds: Option<f64>,
    pub bottlenecks: Vec<ResourceKey>,
}
#[derive(Debug, Clone, Serialize)]
pub struct StreamSimulation {
    pub model: &'static str,
    pub assumptions: Vec<&'static str>,
    pub complete: bool,
    pub unknown_resources: Vec<ResourceKey>,
    pub streams: Vec<StreamEstimate>,
}

fn internal(owner: &str, endpoint: &TopologyEndpoint) -> StreamEndpoint {
    StreamEndpoint::Internal {
        owner_path: owner.into(),
        endpoint: endpoint.clone(),
    }
}
fn fabric(port: &str) -> StreamEndpoint {
    StreamEndpoint::Fabric {
        port_path: port.into(),
    }
}
fn key(owner: Option<&str>, kind: ResourceKind, id: &str) -> ResourceKey {
    ResourceKey {
        owner_path: owner.map(String::from),
        kind,
        id: id.into(),
    }
}

#[derive(Default)]
struct Model {
    adjacency: BTreeMap<StreamEndpoint, Vec<TraversalStep>>,
    capacities: BTreeMap<ResourceKey, Option<u64>>,
}
impl Model {
    fn resources(&mut self, owner: Option<&str>, resources: &[ServiceResource]) {
        for r in resources {
            self.capacities.insert(
                key(owner, ResourceKind::Service, &r.id),
                r.capacity_bytes_per_second,
            );
        }
    }
    fn arc(
        &mut self,
        owner: Option<&str>,
        id: &str,
        medium: &str,
        from: StreamEndpoint,
        to: StreamEndpoint,
        bidirectional: bool,
        resources: &[String],
        binding: bool,
    ) {
        let mut keys: Vec<_> = resources
            .iter()
            .map(|id| key(owner, ResourceKind::Service, id))
            .collect();
        if keys.is_empty() && !binding {
            let unknown = key(owner, ResourceKind::UnmodeledLink, id);
            self.capacities.insert(unknown.clone(), None);
            keys.push(unknown);
        }
        self.adjacency.entry(to.clone()).or_default();
        self.adjacency
            .entry(from.clone())
            .or_default()
            .push(TraversalStep {
                owner_path: owner.map(String::from),
                id: id.into(),
                medium: medium.into(),
                from: from.clone(),
                to: to.clone(),
                resources: keys.clone(),
            });
        if bidirectional {
            self.adjacency
                .entry(to.clone())
                .or_default()
                .push(TraversalStep {
                    owner_path: owner.map(String::from),
                    id: id.into(),
                    medium: medium.into(),
                    from: to,
                    to: from,
                    resources: keys,
                });
        }
    }
    fn build(view: &MaterializedView) -> Result<Self, String> {
        let t = view
            .internal_topology
            .as_ref()
            .ok_or("materialized view has no internal topology")?;
        t.validate(&view.devices)?;
        let mut result = Self::default();
        for instance in &t.instances {
            let owner = instance.owner_path.as_str();
            result.resources(Some(owner), &instance.topology.resources);
            for component in &instance.topology.components {
                result
                    .adjacency
                    .entry(internal(
                        owner,
                        &TopologyEndpoint {
                            component: component.id.clone(),
                            port: None,
                        },
                    ))
                    .or_default();
                for port in &component.ports {
                    result
                        .adjacency
                        .entry(internal(
                            owner,
                            &TopologyEndpoint {
                                component: component.id.clone(),
                                port: Some(port.clone()),
                            },
                        ))
                        .or_default();
                }
            }
            for link in &instance.topology.links {
                result.arc(
                    Some(owner),
                    &link.id,
                    &link.medium,
                    internal(owner, &link.from),
                    internal(owner, &link.to),
                    link.bidirectional,
                    &link.resources,
                    false,
                );
            }
            for binding in &instance.bindings {
                // An exact binding aliases two representations of the same endpoint;
                // it adds no fabricated hardware transfer or capacity.
                result.arc(
                    Some(owner),
                    &format!("binding:{}", binding.fabric_port_path),
                    "identity_binding",
                    internal(owner, &binding.endpoint),
                    fabric(&binding.fabric_port_path),
                    true,
                    &[],
                    true,
                );
            }
        }
        result.resources(None, &t.fabric.resources);
        for link in &t.fabric_links {
            result.arc(
                None,
                &link.id,
                &link.medium.to_string(),
                fabric(&link.from_port),
                fabric(&link.to_port),
                true,
                &link.resources,
                false,
            );
        }
        for transit in &t.fabric.transits {
            result.arc(
                None,
                &transit.id,
                "authored_switch_transit",
                fabric(&transit.from_port),
                fabric(&transit.to_port),
                transit.bidirectional,
                &transit.resources,
                false,
            );
        }
        for arcs in result.adjacency.values_mut() {
            arcs.sort_by(|a, b| (&a.owner_path, &a.id, &a.to).cmp(&(&b.owner_path, &b.id, &b.to)));
        }
        Ok(result)
    }
    fn traverse(&self, stage: &StreamStage) -> Result<StageTraversal, String> {
        if !self.adjacency.contains_key(&stage.from) || !self.adjacency.contains_key(&stage.to) {
            return Err(format!("stage '{}' has unknown endpoint", stage.id));
        }
        if stage.from == stage.to {
            return Err(format!("stage '{}' has identical endpoints", stage.id));
        }
        let mut queue = VecDeque::from([stage.from.clone()]);
        let mut seen = BTreeSet::from([stage.from.clone()]);
        let mut previous = BTreeMap::new();
        while let Some(node) = queue.pop_front() {
            if node == stage.to {
                break;
            }
            for step in &self.adjacency[&node] {
                if seen.insert(step.to.clone()) {
                    previous.insert(step.to.clone(), step.clone());
                    queue.push_back(step.to.clone());
                }
            }
        }
        let mut node = stage.to.clone();
        let mut steps = Vec::new();
        while node != stage.from {
            let step = previous
                .get(&node)
                .ok_or_else(|| format!("stage '{}' has no authored route", stage.id))?
                .clone();
            node = step.from.clone();
            steps.push(step);
        }
        steps.reverse();
        Ok(StageTraversal {
            id: stage.id.clone(),
            steps,
        })
    }
}

/// Traverse all stages and allocate max-min fair simultaneous payload rates.
/// Unknown capacities invalidate rate/completion predictions for the scenario.
pub fn simulate_streams(
    view: &MaterializedView,
    workloads: &[StreamWorkload],
) -> Result<StreamSimulation, String> {
    let model = Model::build(view)?;
    if workloads.is_empty() {
        return Err("stream scenario is empty".into());
    }
    let mut ids = BTreeSet::new();
    let mut demands = Vec::<BTreeMap<ResourceKey, u64>>::new();
    let mut estimates = Vec::new();
    let mut unknown = BTreeSet::new();
    for workload in workloads {
        if workload.id.trim().is_empty()
            || !ids.insert(&workload.id)
            || workload.payload_bytes == 0
            || workload.stages.is_empty()
        {
            return Err("stream workload needs unique id, positive payload, and stages".into());
        }
        let mut stage_ids = BTreeSet::new();
        let mut demand = BTreeMap::<ResourceKey, u64>::new();
        let mut traversals = Vec::new();
        for (index, stage) in workload.stages.iter().enumerate() {
            if stage.id.trim().is_empty() || !stage_ids.insert(&stage.id) {
                return Err("empty or duplicate stream stage identity".into());
            }
            if index > 0 && workload.stages[index - 1].to != stage.from {
                return Err(format!(
                    "stage '{}' is not contiguous with preceding stage",
                    stage.id
                ));
            }
            let traversal = model.traverse(stage)?;
            for step in &traversal.steps {
                for resource in &step.resources {
                    let value = demand.entry(resource.clone()).or_default();
                    *value = value.checked_add(1).ok_or("resource demand overflow")?;
                }
            }
            traversals.push(traversal);
        }
        let mut upper: Option<f64> = None;
        for (resource, &units) in &demand {
            if let Some(capacity) = model.capacities[resource] {
                let bound = capacity as f64 / units as f64;
                upper = Some(upper.map_or(bound, |v| v.min(bound)));
            } else {
                unknown.insert(resource.clone());
            }
        }
        estimates.push(StreamEstimate {
            id: workload.id.clone(),
            stages: traversals,
            demands: demand
                .iter()
                .map(|(resource, &bytes_per_payload_byte)| ResourceDemand {
                    resource: resource.clone(),
                    bytes_per_payload_byte,
                })
                .collect(),
            rate_bytes_per_second: None,
            known_solo_upper_bound_bytes_per_second: upper,
            modeled_payload_seconds: None,
            bottlenecks: vec![],
        });
        demands.push(demand);
    }
    let complete = unknown.is_empty();
    if complete {
        let mut rates = vec![0.0f64; workloads.len()];
        let mut active: BTreeSet<_> = (0..workloads.len()).collect();
        while !active.is_empty() {
            let mut delta = f64::INFINITY;
            let mut candidates = Vec::new();
            for (resource, capacity) in &model.capacities {
                let active_demand: f64 = active
                    .iter()
                    .map(|&i| *demands[i].get(resource).unwrap_or(&0) as f64)
                    .sum();
                if active_demand == 0.0 {
                    continue;
                }
                let used: f64 = demands
                    .iter()
                    .zip(&rates)
                    .map(|(d, r)| *d.get(resource).unwrap_or(&0) as f64 * r)
                    .sum();
                let increase =
                    (capacity.expect("complete capacity") as f64 - used).max(0.0) / active_demand;
                delta = delta.min(increase);
                candidates.push((resource, increase));
            }
            if !delta.is_finite() {
                return Err("stream has no bounded service demand".into());
            }
            for &i in &active {
                rates[i] += delta;
            }
            let limiting: Vec<_> = candidates
                .into_iter()
                .filter(|(_, increase)| (*increase - delta).abs() <= 1e-9 * delta.max(1.0))
                .map(|(r, _)| r.clone())
                .collect();
            let frozen: Vec<_> = active
                .iter()
                .copied()
                .filter(|&i| limiting.iter().any(|r| demands[i].contains_key(r)))
                .collect();
            for i in frozen {
                estimates[i].bottlenecks = limiting
                    .iter()
                    .filter(|r| demands[i].contains_key(*r))
                    .cloned()
                    .collect();
                active.remove(&i);
            }
        }
        for (index, estimate) in estimates.iter_mut().enumerate() {
            estimate.rate_bytes_per_second = Some(rates[index]);
            estimate.modeled_payload_seconds =
                Some(workloads[index].payload_bytes as f64 / rates[index]);
        }
    }
    Ok(StreamSimulation { model: "computwin.staged_stream.steady_state.v1", complete, unknown_resources: unknown.into_iter().collect(), streams: estimates,
        assumptions: vec!["synthetic authored capacities; uncalibrated hardware model", "stages pipeline in steady state; no startup latency or protocol overhead", "one service byte per payload byte per resource traversal", "simultaneous streams use max-min fair rates while all remain active", "deterministic minimum-hop routing per explicit stage; ties use exact link identities", "bidirectional links share declared resource capacity; separate resources model independent directions", "payload seconds exclude startup and changes when another stream finishes"],
    })
}
