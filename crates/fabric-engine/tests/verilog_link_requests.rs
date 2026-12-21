#![cfg(feature = "verilog")]
//! RT-ARCH-122: logical connection requests (`link_request`).
//!
//! A `link_request` cell is a nonhardware two-terminal request. Its
//! `RT_ALLOWED_CABLE_STOCK` cell clause is required and names the hard set of
//! authored cable stock; `RT_PREFERRED_CABLE_STOCK` only ranks inside that set.
//! The realized cable keeps the request's instance path, its length is the
//! selected stock's authored fact, and its route comes only from an explicit
//! `RT_REQUIRED_ROUTE` clause. Expected values here are written from those
//! rules and the fixture's integer geometry, not from engine output.
use fabric_engine::model_store::{physical, StoredModel, LINK_REQUESTS_FACT};
use fabric_engine::term_graph::{producer_fact, Val};
use fabric_engine::verilog_constraints::PreferenceAssessment;
use fabric_engine::verilog_link_requests::{
    decode_term_fact, validate_persisted, LinkRequests, LINK_REQUEST_ENCODING,
};
use fabric_engine::verilog_resolution::{ResolutionEvidence, ResolutionFailure};
use fabric_model::normalized::TermKey;
use fabric_model::optical::ConstraintMode;
use fabric_verilog::{
    constraints::{ConstraintObligation, ConstraintSet},
    specification::SpecificationRegistry,
};
use serde_json::{json, Value};
use std::{fs, path::Path};

const REQUEST: &str = "site/link0";
/// Stock A is 5 m long, stock B 9 m. Canonical stock order is A < B.
const STOCK_A: &str = "example.stock-a.v1";
const STOCK_B: &str = "example.stock-b.v1";
/// Route A is 4 m and route B 8 m between the two connector positions, which
/// are 4 m apart in a straight line.
const ROUTE_A: [&str; 2] = ["a0x", "a0y"];
const ROUTE_B: [&str; 3] = ["b0x", "b0y", "b0z"];

fn segment(id: &str, from: &str, to: &str, points: [[u64; 3]; 2]) -> Value {
    json!({"id": id, "from": from, "to": to, "polyline": points})
}

fn specifications() -> Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/verilog/ranked-route-stock/devices.json"
    ))
    .unwrap()
}

const HDL: &str = include_str!("../../../tests/fixtures/verilog/ranked-route-stock/design.v");

const POSITIONS: &str = "\
set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/left0/uplink]
set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/right0/uplink]
";

fn project_with_domains(
    script: &str,
    objectives: &[&str],
    specs: &Value,
    domains: Value,
) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let hdl = if domains.as_object().is_some_and(|m| !m.is_empty()) {
        HDL.replace("module design;", "module design #(parameter EXTRA = 0);")
    } else {
        HDL.to_owned()
    };
    fs::write(dir.path().join("design.v"), hdl).unwrap();
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        format!("{POSITIONS}{script}"),
    )
    .unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],
               "specifications":["devices.json"],"constraints":["constraints.tcl"],
               "parameters":{},"parameter_domains":domains,"objectives":objectives})
        .to_string(),
    )
    .unwrap();
    dir
}

fn project(script: &str, objectives: &[&str], specs: &Value) -> tempfile::TempDir {
    project_with_domains(script, objectives, specs, json!({}))
}

struct ResolvedDesign {
    stored: StoredModel,
    link_requests: LinkRequests,
    resolution: ResolutionEvidence,
    preference_assessments: Vec<PreferenceAssessment>,
}

impl std::fmt::Debug for ResolvedDesign {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedDesign")
            .field("link_requests", &self.link_requests)
            .finish()
    }
}

fn place_saved_requests(stored: &StoredModel) -> LinkRequests {
    let model = &stored.model;
    let mut requests = LinkRequests::default();
    for row in stored.graph.rows("term_fact") {
        let [Val::Int(term), Val::Text(name), Val::Text(text)] = row.as_slice() else {
            continue;
        };
        if name != LINK_REQUESTS_FACT {
            continue;
        }
        let term = TermKey(u32::try_from(*term).unwrap());
        let count = *model.placement_counts.get(&term).unwrap();
        let report = decode_term_fact(text).unwrap();
        for rank in 0..count {
            let owner = if model.variant_contexts.contains_key(&term) {
                model.variant_path_at(term, rank).unwrap()
            } else {
                model.nth_free_path(term, rank).unwrap()
            }
            .unwrap();
            for realized in &report.realizations {
                let mut placed = realized.clone();
                if !owner.is_empty() {
                    placed.request = format!("{owner}/{}", placed.request);
                }
                requests.realizations.push(placed);
            }
        }
    }
    if !requests.realizations.is_empty() {
        requests.encoding = LINK_REQUEST_ENCODING.into();
        requests
            .realizations
            .sort_by(|a, b| a.request.cmp(&b.request));
    }
    requests
}

fn placed_bound_components(stored: &StoredModel) -> fabric_engine::verilog::BoundComponents {
    let tables = stored.component_tables().unwrap();
    let mut decoded = std::collections::BTreeMap::new();
    for (binding_id, mut record) in tables.component_bindings {
        let obj = record.as_object_mut().unwrap();
        let spec_id = obj.remove("specification_id").unwrap();
        let spec = tables.component_specifications[spec_id.as_str().unwrap()].clone();
        obj.insert("specification".to_owned(), spec);
        let bound: fabric_verilog::specification::BoundSpecification =
            serde_json::from_value(record).unwrap();
        decoded.insert(binding_id, std::sync::Arc::new(bound));
    }
    tables
        .components
        .into_iter()
        .map(|(path, binding_id)| (path, decoded[&binding_id].clone()))
        .collect()
}

fn placed_authored_constraints(stored: &StoredModel) -> ConstraintSet {
    let Some(capture) = stored.producer.get("constraint_evaluation") else {
        return stored
            .constraint_declarations()
            .unwrap()
            .unwrap_or_else(|| {
                serde_json::from_value(json!({
                    "encoding": "computwin.constraints.v1",
                    "source_documents": [],
                    "obligations": []
                }))
                .unwrap()
            });
    };
    let mut constraints: ConstraintSet = serde_json::from_value(capture["root"].clone()).unwrap();
    if let Some(blocks) = capture.get("blocks").and_then(Value::as_object) {
        for (term_id, block) in blocks {
            let term = TermKey(term_id.parse::<u32>().unwrap());
            let Some(&count) = stored.model.placement_counts.get(&term) else {
                continue;
            };
            let Some(clauses) = block.get("obligations").and_then(Value::as_array) else {
                continue;
            };
            for rank in 0..count {
                let owner = if stored.model.variant_contexts.contains_key(&term) {
                    stored.model.variant_path_at(term, rank).unwrap()
                } else {
                    stored.model.nth_free_path(term, rank).unwrap()
                }
                .unwrap();
                for clause in clauses {
                    let mut ob_val = clause["obligation"].clone();
                    if !owner.is_empty() {
                        if let Some(target) = ob_val["target"].as_str() {
                            ob_val["target"] = json!(format!("{owner}/{target}"));
                        }
                        ob_val["id"] = json!(obligation_id(&ob_val));
                    }
                    let ob: ConstraintObligation = serde_json::from_value(ob_val).unwrap();
                    constraints.obligations.push(ob);
                }
            }
        }
    }
    constraints
}

fn resolved_from_stored(stored: StoredModel) -> ResolvedDesign {
    let link_requests = place_saved_requests(&stored);
    let resolution: ResolutionEvidence = producer_fact(&stored, "resolution")
        .unwrap()
        .or_else(|| stored.producer.get("resolution").cloned())
        .map(|v| serde_json::from_value(v).unwrap())
        .unwrap_or_default();
    let preference_assessments: Vec<PreferenceAssessment> =
        producer_fact(&stored, "preference_assessments")
            .unwrap()
            .or_else(|| stored.producer.get("preference_assessments").cloned())
            .map(|v| serde_json::from_value(v).unwrap())
            .unwrap_or_default();
    ResolvedDesign {
        stored,
        link_requests,
        resolution,
        preference_assessments,
    }
}

fn build_stored_from_path(entry: &Path, mode: ConstraintMode) -> anyhow::Result<StoredModel> {
    let out = tempfile::tempdir().unwrap();
    physical::build_archive(entry, out.path(), mode, false)?;
    let (_, db) = physical::open_archive(out.path())?;
    physical::load_primary(&db)
}

fn resolve_project_with_domains(
    script: &str,
    objectives: &[&str],
    specs: &Value,
    domains: Value,
) -> anyhow::Result<ResolvedDesign> {
    let dir = project_with_domains(script, objectives, specs, domains);
    let stored = build_stored_from_path(&dir.path().join("design.v"), ConstraintMode::Strict)?;
    Ok(resolved_from_stored(stored))
}

fn resolve_project(
    script: &str,
    objectives: &[&str],
    specs: &Value,
) -> anyhow::Result<ResolvedDesign> {
    resolve_project_with_domains(script, objectives, specs, json!({}))
}

fn resolve(script: &str, objectives: &[&str]) -> anyhow::Result<ResolvedDesign> {
    resolve_project(script, objectives, &specifications())
}

fn allowed(stocks: &[&str]) -> String {
    format!(
        "set_property RT_ALLOWED_CABLE_STOCK {{{}}} [get_cells {REQUEST}]\n",
        stocks.join(" ")
    )
}

fn preferred(stocks: &[&str]) -> String {
    format!(
        "set_property RT_PREFERRED_CABLE_STOCK {{{}}} [get_cells {REQUEST}]\n",
        stocks.join(" ")
    )
}

fn required_route(route: &[&str]) -> String {
    format!(
        "set_property RT_ROUTE_POLICY fixed [get_cells {REQUEST}]\n\
         set_property RT_REQUIRED_ROUTE {{{{{}}}}} [get_cells {REQUEST}]\n",
        route.join(" ")
    )
}

fn selected_stock(compiled: &ResolvedDesign) -> &str {
    let realizations = &compiled.link_requests.realizations;
    assert_eq!(realizations.len(), 1);
    assert_eq!(realizations[0].request, REQUEST);
    let (term, _) = resolve_instance_terms(&compiled.stored.model, REQUEST);
    assert_eq!(
        compiled.stored.term_specification(term).unwrap()["id"],
        realizations[0].stock,
        "the realized cable is the request's own instance path"
    );
    &realizations[0].stock
}

fn message(error: &anyhow::Error) -> String {
    format!("{error:#}")
}

#[test]
fn request_realizes_the_first_canonical_allowed_stock_at_its_own_path() {
    // Authored out of canonical order: the canonical first stock still wins.
    let compiled = resolve(&allowed(&[STOCK_B, STOCK_A]), &[]).unwrap();
    assert_eq!(selected_stock(&compiled), STOCK_A);
    assert_eq!(
        compiled.link_requests.encoding,
        fabric_engine::verilog_link_requests::LINK_REQUEST_ENCODING
    );
    let realization = &compiled.link_requests.realizations[0];
    assert_eq!(realization.request_specification.id, "example.link.v1");
    // POSITIONS occupy constraint lines 1-2; the allowed clause is line 3.
    assert_eq!(realization.sources.len(), 1);
    assert_eq!(realization.sources[0].line, Some(3));
    let (term, _) = resolve_instance_terms(&compiled.stored.model, REQUEST);
    let cable = compiled.stored.term_specification(term).unwrap();
    assert_eq!(cable["kind"], json!("cable"));
    // Length is the stock's authored fact, never computed from geometry.
    assert_eq!(cable["facts"]["length"]["value"]["literal"], json!(5000));
    assert!(
        compiled.resolution.selected_routes.is_empty(),
        "no route is inferred for a request without RT_REQUIRED_ROUTE"
    );
}

#[test]
fn missing_allowed_stock_is_rejected_and_preference_never_supplies_it() {
    for script in [String::new(), preferred(&[STOCK_A])] {
        let error = resolve(&script, &["RT_PREFERRED_CABLE_STOCK"])
            .expect_err("a request without RT_ALLOWED_CABLE_STOCK has no stock");
        assert!(
            message(&error)
                .contains("link_request site/link0 requires RT_ALLOWED_CABLE_STOCK on its cell"),
            "{error:#}"
        );
        assert!(
            error.downcast_ref::<ResolutionFailure>().is_none(),
            "a missing requirement is an input error, not infeasibility: {error:#}"
        );
    }
}

#[test]
fn preference_ranks_inside_allowed_stock_and_never_relaxes_it() {
    let objective = ["RT_PREFERRED_CABLE_STOCK"];
    // Preferring a disallowed stock does not admit it.
    let compiled = resolve(
        &(allowed(&[STOCK_A]) + &preferred(&[STOCK_B, STOCK_A])),
        &objective,
    )
    .unwrap();
    assert_eq!(selected_stock(&compiled), STOCK_A);
    assert_eq!(compiled.preference_assessments.len(), 1);
    assert_eq!(compiled.preference_assessments[0].target, REQUEST);
    assert_eq!(compiled.preference_assessments[0].rank, 1);
    // Within the allowed set the preference picks a non-canonical stock.
    let compiled = resolve(
        &(allowed(&[STOCK_A, STOCK_B]) + &preferred(&[STOCK_B, STOCK_A])),
        &objective,
    )
    .unwrap();
    assert_eq!(selected_stock(&compiled), STOCK_B);
    assert_eq!(compiled.preference_assessments[0].rank, 0);
    assert_eq!(
        compiled
            .resolution
            .candidates
            .iter()
            .filter(|c| c.feasible)
            .count(),
        2,
        "both allowed stocks are complete feasible candidates"
    );
    // An authored preference still requires its manifest objective.
    let error = resolve(
        &(allowed(&[STOCK_A, STOCK_B]) + &preferred(&[STOCK_B])),
        &[],
    )
    .unwrap_err();
    assert!(
        message(&error).contains("requires its manifest objective"),
        "{error:#}"
    );
}

#[test]
fn route_comes_only_from_required_route_and_bounds_the_stock() {
    // Route B is 8 m: the canonical 5 m stock A is rejected for that candidate
    // only, and the 9 m stock B is selected.
    let compiled = resolve(
        &(allowed(&[STOCK_A, STOCK_B]) + &required_route(&ROUTE_B)),
        &[],
    )
    .unwrap();
    assert_eq!(selected_stock(&compiled), STOCK_B);
    let routes = &compiled.resolution.selected_routes;
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].target, REQUEST);
    assert_eq!(routes[0].segments, ROUTE_B);
    let outcomes = &compiled.resolution.candidates;
    assert_eq!(
        outcomes.iter().map(|c| c.feasible).collect::<Vec<_>>(),
        [false, true]
    );
    // Route A (4 m) fits the canonical stock A.
    let compiled = resolve(
        &(allowed(&[STOCK_A, STOCK_B]) + &required_route(&ROUTE_A)),
        &[],
    )
    .unwrap();
    assert_eq!(selected_stock(&compiled), STOCK_A);
    assert_eq!(compiled.resolution.selected_routes[0].segments, ROUTE_A);
    // With only the short stock allowed, route B is infeasible: the request is
    // never lengthened or rerouted.
    let error = resolve(&(allowed(&[STOCK_A]) + &required_route(&ROUTE_B)), &[]).unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::Infeasible(_))
        ),
        "{error:#}"
    );
}

#[test]
fn stock_candidates_consume_the_search_budget() {
    // Route B needs the second stock candidate; exhausting the 4096-candidate search
    // budget before the second stock candidate stops the search as a resource limit,
    // never as infeasibility or a selection.
    let script = allowed(&[STOCK_A, STOCK_B]) + &required_route(&ROUTE_B);
    let full_domains = json!({"EXTRA": (0..4096).collect::<Vec<i64>>()});
    let error = resolve_project_with_domains(&script, &[], &specifications(), full_domains)
        .err()
        .expect("stock candidate past the budget must stop at ResourceLimit");
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::ResourceLimit(_))
        ),
        "{error:#}"
    );
    assert!(
        message(&error).contains("cable-stock candidates exceed configured maximum"),
        "{error:#}"
    );
    let within_budget = json!({"EXTRA": [0]});
    let compiled =
        resolve_project_with_domains(&script, &[], &specifications(), within_budget).unwrap();
    assert_eq!(selected_stock(&compiled), STOCK_B);
}

#[test]
fn net_stock_clauses_constrain_the_realized_cable() {
    let script = allowed(&[STOCK_A, STOCK_B])
        + &format!("set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_B}}} [get_nets site/l0]\n");
    let compiled = resolve(&script, &[]).unwrap();
    assert_eq!(selected_stock(&compiled), STOCK_B);
    // Distinct cell clauses intersect.
    let compiled = resolve(&(allowed(&[STOCK_A, STOCK_B]) + &allowed(&[STOCK_B])), &[]).unwrap();
    assert_eq!(selected_stock(&compiled), STOCK_B);
    assert_eq!(compiled.link_requests.realizations[0].sources.len(), 2);
    // Disjoint authored sets are a source-located hard conflict.
    let error = resolve(&(allowed(&[STOCK_A]) + &allowed(&[STOCK_B])), &[]).unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::Infeasible(_))
        ),
        "{error:#}"
    );
    assert!(
        message(&error).contains(
            "constraints.tcl:4: conflicting RT_ALLOWED_CABLE_STOCK on site/link0: empty intersection"
        ),
        "{error:#}"
    );
}

#[test]
fn unknown_incompatible_and_misplaced_stock_are_input_errors() {
    let cases = [
        (
            allowed(&["example.nope.v1"]),
            "unknown cable stock specification example.nope.v1",
        ),
        (
            allowed(&["example.server.v1"]),
            "allowed stock example.server.v1 is a Computer, not cable stock",
        ),
        // Every authored ID is checked, not only the intersection.
        (
            allowed(&[STOCK_A]) + &allowed(&[STOCK_A, "example.nope.v1"]),
            "unknown cable stock specification example.nope.v1",
        ),
        (
            allowed(&[STOCK_A])
                + &format!(
                    "set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/left0]\n"
                ),
            "cable stock on cell site/left0 requires a link_request cell",
        ),
    ];
    for (script, expected) in cases {
        let error = resolve(&script, &[]).unwrap_err();
        assert!(message(&error).contains(expected), "{expected}: {error:#}");
        assert!(
            error.downcast_ref::<ResolutionFailure>().is_none(),
            "{expected}: an input error is not infeasibility: {error:#}"
        );
    }
    // Stock with other interface names cannot realize the request.
    let mut specs = specifications();
    for component in specs["components"].as_array_mut().unwrap() {
        if component["id"] == STOCK_B {
            let interfaces = component["interfaces"].as_object_mut().unwrap();
            let a = interfaces.remove("a").unwrap();
            interfaces.insert("near".into(), a);
        }
    }
    let error = resolve_project(&allowed(&[STOCK_A, STOCK_B]), &[], &specs)
        .err()
        .unwrap();
    assert!(
        message(&error).contains("allowed stock example.stock-b.v1 interfaces"),
        "{error:#}"
    );
}

#[test]
fn persisted_requests_reopen_and_reject_forgeries() {
    let dir = project(
        &(allowed(&[STOCK_A, STOCK_B]) + &required_route(&ROUTE_B)),
        &[],
        &specifications(),
    );
    let entry = dir.path().join("design.v");
    let archive = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false).unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = physical::rebuild_matching(
        &entry,
        replay_dir.path(),
        ConstraintMode::Strict,
        &built.seal,
    )
    .unwrap();
    assert_eq!(replayed.model_id, built.seal.model_id);
    assert_eq!(replayed.sha256, built.seal.sha256);

    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let reopened = physical::load_primary(&db).unwrap();
    let requests = place_saved_requests(&reopened);
    let components = placed_bound_components(&reopened);
    let constraints = placed_authored_constraints(&reopened);
    assert_eq!(requests.encoding, LINK_REQUEST_ENCODING);
    assert_eq!(components[REQUEST].specification.id, STOCK_B);
    validate_persisted(&requests, &components, &constraints).unwrap();

    // Designs without requests have no section.
    let plain = resolve_project_without_request();
    assert!(producer_fact(&plain, LINK_REQUESTS_FACT).unwrap().is_none());
    assert!(place_saved_requests(&plain).is_empty());

    let saved_requests = serde_json::to_value(&requests).unwrap();
    let saved_constraints = serde_json::to_value(&constraints).unwrap();
    let forge = |edit: &dyn Fn(&mut Value, &mut Value), expected: &str| {
        let mut forged_req = saved_requests.clone();
        let mut forged_con = saved_constraints.clone();
        edit(&mut forged_req, &mut forged_con);
        let parsed_req: anyhow::Result<LinkRequests> = if forged_req.is_null() {
            Ok(LinkRequests::default())
        } else {
            serde_json::from_value(forged_req).map_err(Into::into)
        };
        let error = parsed_req
            .and_then(|req| {
                let con: ConstraintSet = serde_json::from_value(forged_con)?;
                validate_persisted(&req, &components, &con)
            })
            .expect_err(expected);
        assert!(message(&error).contains(expected), "{expected}: {error:#}");
    };
    // One format: v1 is read (above); any other token is rejected with the common message.
    let accepted = LINK_REQUEST_ENCODING;
    assert_eq!(accepted, "computwin.link-requests.v1");
    for found in [
        "computwin.link-requests.v2",
        "computwin.link-requests.v0",
        "racktwin.link-requests.v1",
        "",
    ] {
        forge(
            &|req, _| req["encoding"] = json!(found),
            &format!("unsupported link request format: found {found}, accepted {accepted}"),
        );
    }
    forge(
        &|req, _| *req = Value::Null,
        "cable stock on cell site/link0 requires a link_request cell",
    );
    forge(
        &|req, _| req["realizations"] = json!([]),
        "cable stock on cell site/link0 requires a link_request cell",
    );
    forge(
        &|req, _| req["realizations"][0]["stock"] = json!(STOCK_A),
        "persisted link_request site/link0 stock example.stock-a.v1 differs from its captured cable example.stock-b.v1",
    );
    forge(
        &|req, _| req["realizations"][0]["request_specification"]["kind"] = json!("cable"),
        "does not capture a link_request specification",
    );
    // The authored allowed set no longer admits the captured stock. The
    // obligation is re-identified so only the link-request recheck can object.
    forge(
        &|_, con| {
            for obligation in con["obligations"].as_array_mut().unwrap() {
                let value = obligation["value"].to_string();
                if obligation["target"] == REQUEST && value.contains(STOCK_A) {
                    obligation["value"] =
                        serde_json::from_str(&value.replace(&format!(",\"{STOCK_B}\""), ""))
                            .unwrap();
                    obligation["id"] = json!(obligation_id(obligation));
                }
            }
        },
        "persisted link_request site/link0 stock example.stock-b.v1 is outside its allowed stock set",
    );
    forge(
        &|req, _| req["realizations"][0]["sources"] = json!([]),
        "sources differ from its authored stock clauses",
    );
    forge(
        &|req, _| req["realizations"][0]["request"] = json!("site/left0"),
        "persisted link_request site/left0 stock example.stock-b.v1 differs",
    );
}

/// `ConstraintObligation::id` over the persisted JSON fields.
fn obligation_id(obligation: &Value) -> String {
    use sha2::{Digest, Sha256};
    let prop: fabric_verilog::constraints::ConstraintProperty =
        serde_json::from_value(obligation["property"].clone()).unwrap();
    let bytes = serde_json::to_vec(&(
        "computwin.constraint-obligation.v1",
        &obligation["kind"],
        &obligation["target"],
        prop.name(),
        &obligation["value"],
        &obligation["is_default"],
    ))
    .unwrap();
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn resolve_project_without_request() -> StoredModel {
    let dir = tempfile::tempdir().unwrap();
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "devices.json", "design.json"] {
        fs::copy(base.join(name), dir.path().join(name)).unwrap();
    }
    if base.join("constraints.tcl").exists() {
        fs::copy(
            base.join("constraints.tcl"),
            dir.path().join("constraints.tcl"),
        )
        .unwrap();
    }
    build_stored_from_path(&dir.path().join("design.v"), ConstraintMode::Strict).unwrap()
}

#[test]
fn link_request_specification_is_nonhardware_and_two_ended() {
    let request = |edit: &dyn Fn(&mut Value)| {
        let mut specs = specifications();
        for component in specs["components"].as_array_mut().unwrap() {
            if component["id"] == "example.link.v1" {
                edit(component);
            }
        }
        SpecificationRegistry::from_json(&specs.to_string())
            .map(|_| ())
            .map_err(|error| format!("{error:#}"))
    };
    request(&|_| {}).unwrap();
    let nonhardware = "link_request is nonhardware";
    for (edit, expected) in [
        (
            Box::new(|c: &mut Value| {
                c["facts"] = json!({"length": {"value": {"literal": 1000}, "unit": "millimeters"}})
            }) as Box<dyn Fn(&mut Value)>,
            nonhardware,
        ),
        (
            Box::new(|c: &mut Value| c["terminals"][0]["connector"] = json!("LcDuplex")),
            nonhardware,
        ),
        (
            Box::new(|c: &mut Value| c["terminals"][1]["modes"] = json!(["eth100"])),
            nonhardware,
        ),
        (
            Box::new(|c: &mut Value| c["part_number"] = json!("PN-1")),
            nonhardware,
        ),
        (
            Box::new(|c: &mut Value| {
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"id": "c", "modes": []}));
                c["interfaces"]["c"] = json!({"direction": "inout", "granularity": "link",
                    "binding": {"kind": "fixed", "terminals": ["c"]}, "required": true});
            }),
            "link_request requires exactly two link interfaces of one fixed terminal each",
        ),
    ] {
        let error = request(&*edit).expect_err(expected);
        assert!(error.contains(expected), "{expected}: {error}");
    }
}

/// The body of the fence after `<!-- rt-example: {id} -->` in the contract.
fn contract_example(id: &str) -> String {
    let contract = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/contracts/verilog-design-conventions.md"),
    )
    .unwrap();
    let marker = format!("<!-- rt-example: {id} -->\n");
    let start = contract.find(&marker).expect("registered example marker") + marker.len();
    let rest = &contract[start..];
    let body = &rest[rest.find('\n').unwrap() + 1..];
    body[..body.find("\n```").unwrap()].to_owned()
}

#[test]
fn contract_link_request_examples_compile_through_the_engine() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct/devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(base).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let fiber = components.pop().unwrap();
    components[0]["id"] = json!("example.host.v1");
    for (id, length) in [("example.fiber-3m.v1", 3000), ("example.fiber-5m.v1", 5000)] {
        let mut cable = fiber.clone();
        cable["id"] = json!(id);
        cable["facts"]["length"]["value"]["literal"] = json!(length);
        components.push(cable);
    }
    components.push(serde_json::from_str(&contract_example("link-request-specification")).unwrap());
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        dir.path().join("design.v"),
        contract_example("link-request-library"),
    )
    .unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        contract_example("tcl-link-request") + "\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],
               "specifications":["devices.json"],"constraints":["constraints.tcl"],
               "parameters":{},"parameter_domains":{},
               "objectives":["RT_PREFERRED_CABLE_STOCK"]})
        .to_string(),
    )
    .unwrap();
    let compiled = resolve_from_entry(&dir.path().join("design.v"), ConstraintMode::Strict);
    let realizations = &compiled.link_requests.realizations;
    assert_eq!(realizations.len(), 1);
    assert_eq!(realizations[0].request, "link");
    // The preference ranks the 5 m stock first inside the allowed set.
    assert_eq!(realizations[0].stock, "example.fiber-5m.v1");
    let components = placed_bound_components(&compiled.stored);
    assert_eq!(components["link"].specification.id, "example.fiber-5m.v1");
    assert_eq!(
        realizations[0]
            .sources
            .iter()
            .map(|s| s.line)
            .collect::<Vec<_>>(),
        [Some(1), Some(2)]
    );
}

fn resolve_from_entry(entry: &Path, mode: ConstraintMode) -> ResolvedDesign {
    let stored = build_stored_from_path(entry, mode).unwrap();
    resolved_from_stored(stored)
}

/// RT-ARCH-1017 (T3): a link request with one allowed stock builds on the term track as that
/// cable, through a derived part type, and the connections its model
/// expands to equal the flat build's. Two requests of one module type with one clause each share
/// the derived type (one per distinct stock set, not per placement).
#[test]
fn a_link_request_builds_as_terms_equal_to_flat() {
    let hdl = r#"
(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *)
module link(inout wire a, b); endmodule
module pair;
    wire l0, r0;
    server left0(.uplink(l0)); server right0(.uplink(r0));
    link link0(.a(l0), .b(r0));
endmodule
module design; pair p0(); pair p1(); endmodule
"#;
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("design.v"), hdl).unwrap();
    fs::write(
        dir.path().join("devices.json"),
        specifications().to_string(),
    )
    .unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        format!(
            "current_block pair {{
{}}}
",
            allowed(&[STOCK_A]).replace(REQUEST, "link0")
        ),
    )
    .unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],
               "specifications":["devices.json"],"constraints":["constraints.tcl"],
               "parameters":{},"parameter_domains":{},"objectives":[]})
        .to_string(),
    )
    .unwrap();
    let entry = dir.path().join("design.v");
    // The term lowering with the specialization the term entry runs before it (the design rows
    // of a two-server design are a different construct, T11).
    let project = fabric_verilog::project::Project::load(&entry).unwrap();
    let mut elaborator = fabric_verilog::elaborate::Elaborator::default();
    elaborator.omit_index_copies = true;
    let blocks = elaborator
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let evaluated = fabric_engine::build::scoped::evaluate(&project, &blocks).unwrap();
    let (design, evaluated) =
        fabric_engine::build::specialize::switch_tiers(&blocks, &evaluated, &registry)
            .unwrap()
            .expect("the clause realizes the requests");
    let cx = fabric_engine::build::BuildCx::new(&design, &registry)
        .unwrap()
        .with_scoped(&evaluated);
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let terms = fabric_engine::build::expand::expand_rows(&model).unwrap();
    assert_eq!(terms.connections.len(), 2);
    assert_eq!(
        terms
            .connections
            .iter()
            .map(|c| (
                c.src_path.as_str(),
                c.dst_path.as_str(),
                c.cable_name.as_deref(),
                c.length_nm.map(|l| l.nm()),
            ))
            .collect::<Vec<_>>(),
        vec![
            (
                "p0/left0/nic0",
                "p0/right0/nic0",
                Some("p0/link0"),
                Some(5_000_000_000)
            ),
            (
                "p1/left0/nic0",
                "p1/right0/nic0",
                Some("p1/link0"),
                Some(5_000_000_000)
            ),
        ]
    );
    // The realized requests, from the structure: one cell of the term `pair`, whatever the
    // number of pairs, with the specification, the stock and the origin of its clause.
    let realized = fabric_engine::build::specialize::realized_requests(&cx).unwrap();
    assert_eq!(realized.len(), 1, "{realized:?}");
    let (_, cell, specification, stock, sources) = &realized[0];
    assert_eq!(
        (cell.as_str(), specification.as_str(), stock.as_str()),
        ("link0", "example.link.v1", STOCK_A)
    );
    assert_eq!(sources.len(), 1);
    // One derived part type for the request, however many pairs place it.
    let derived: Vec<&String> = design
        .tree
        .types
        .keys()
        .filter(|l| l.contains("@#cable_stock="))
        .collect();
    assert_eq!(derived.len(), 1, "{derived:?}");
}

fn stage_repeated_link_requests() -> tempfile::TempDir {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = tempfile::tempdir().unwrap();
    let design = source.path().join("design.v");
    fs::copy(
        repo.join("examples/designs/lane-shuffle-two-stage/components.v"),
        source.path().join("components.v"),
    )
    .unwrap();
    let mut specs: Value = serde_json::from_slice(
        &fs::read(repo.join("specifications/configured/lane-shuffle-two-stage.json")).unwrap(),
    )
    .unwrap();
    let request = specifications()["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "link_request")
        .unwrap()
        .clone();
    specs["components"].as_array_mut().unwrap().push(request);
    fs::write(source.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        source.path().join("design.json"),
        r#"{"format":"computwin.design.v1","top":"design","sources":["design.v","components.v"],
            "specifications":["devices.json"],"constraints":["constraints.tcl"]}"#,
    )
    .unwrap();
    fs::write(
        &design,
        r#"(* blackbox, rt_spec = "example.link.v1" *)
module link_req #(parameter LENGTH_MM=3000)(inout wire a, b); endmodule
module pair;
    wire [1:0] nics, down;
    wire [7:0] unused;
    ls_computer host0(.nic(nics[0]));
    ls_computer host1(.nic(nics[1]));
    link_req link0(.a(nics[0]), .b(down[0]));
    link_req link1(.a(nics[1]), .b(down[1]));
    ls_leaf leaf(.down(down), .up(unused));
endmodule
module design;
    pair p0();
    pair p1();
endmodule
"#,
    )
    .unwrap();
    fs::write(
        source.path().join("constraints.tcl"),
        r#"current_block pair {
    set_property RT_ALLOWED_CABLE_STOCK {lane-shuffle.fiber.v1} [get_cells link0]
    set_property RT_ALLOWED_CABLE_STOCK {lane-shuffle.fiber.v1} [get_cells link1]
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins host0/nic] {*}[get_pins host1/nic]] [get_domains fabric]
    set_property RT_MAX_HOP_COUNT 4 [get_domains fabric]
}
"#,
    )
    .unwrap();
    source
}

#[test]
fn source_inspection_replays_realized_stock_and_its_authored_placement() {
    let single = project("", &[], &specifications());
    fs::write(single.path().join("constraints.tcl"), allowed(&[STOCK_B])).unwrap();
    let repeated = stage_repeated_link_requests();
    for (source, requests) in [
        (&single, &["site/link0"][..]),
        (
            &repeated,
            &["p0/link0", "p0/link1", "p1/link0", "p1/link1"][..],
        ),
    ] {
        let manifest = source.path().join("design.json");
        let design = source.path().join("design.v");
        let ref_archive = tempfile::tempdir().unwrap();
        let ref_built =
            physical::build_archive(&manifest, ref_archive.path(), Default::default(), false)
                .unwrap();
        let (_, ref_db) = physical::open_archive(ref_archive.path()).unwrap();
        let ref_stored = physical::load_primary(&ref_db).unwrap();
        let ref_requests = place_saved_requests(&ref_stored);
        let ref_components = placed_bound_components(&ref_stored);
        let ref_constraints = placed_authored_constraints(&ref_stored);
        let ref_fabric = ref_stored.fabric().unwrap();
        assert_eq!(
            ref_requests
                .realizations
                .iter()
                .map(|request| request.request.as_str())
                .collect::<Vec<_>>(),
            requests
        );

        for entry in [&design, &manifest] {
            let archive = tempfile::tempdir().unwrap();
            let built =
                physical::build_archive(entry, archive.path(), Default::default(), false).unwrap();
            assert_eq!(built.seal.model_id, ref_built.seal.model_id);
            let (_, db) = physical::open_archive(archive.path()).unwrap();
            let stored = physical::load_primary(&db).unwrap();
            assert!(stored.instances > 1);
            assert_eq!(
                serde_json::to_value(stored.fabric().unwrap()).unwrap(),
                serde_json::to_value(&ref_fabric).unwrap(),
                "{entry:?}"
            );
            let placed = place_saved_requests(&stored);
            validate_persisted(&placed, &ref_components, &ref_constraints).unwrap();
            assert_eq!(placed, ref_requests, "{entry:?}");
            assert!(producer_fact(&stored, LINK_REQUESTS_FACT)
                .unwrap()
                .is_some());
        }

        if requests.len() > 1 {
            let archive = tempfile::tempdir().unwrap();
            physical::build_archive(&manifest, archive.path(), Default::default(), false).unwrap();
            let sqlite_path = archive.path().join("model.sqlite");
            let original_bytes = fs::read(&sqlite_path).unwrap();

            {
                let db = rusqlite::Connection::open(&sqlite_path).unwrap();
                db.execute(
                    "delete from definition_assessment where name='link_requests'",
                    [],
                )
                .unwrap();
                let missing = physical::load_primary(&db).unwrap();
                assert!(producer_fact(&missing, LINK_REQUESTS_FACT)
                    .unwrap()
                    .is_none());
                assert!(validate_persisted(
                    &place_saved_requests(&missing),
                    &ref_components,
                    &ref_constraints
                )
                .is_err());
            }

            fs::write(&sqlite_path, &original_bytes).unwrap();
            {
                let db = rusqlite::Connection::open(&sqlite_path).unwrap();
                let text: String = db
                    .query_row(
                        "select result from definition_assessment where name='link_requests' limit 1",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap();
                let mut disclosure: Value = serde_json::from_str(&text).unwrap();
                disclosure["realizations"][0]["sources"][0]["line"] = json!(9000);
                db.execute(
                    "update definition_assessment set result=? where name='link_requests'",
                    [disclosure.to_string()],
                )
                .unwrap();
                let forged = physical::load_primary(&db).unwrap();
                let error = validate_persisted(
                    &place_saved_requests(&forged),
                    &ref_components,
                    &ref_constraints,
                )
                .unwrap_err();
                assert!(
                    format!("{error:#}").contains("sources differ from its authored stock clauses"),
                    "{error:#}"
                );
            }
        }
    }
}

#[test]
fn source_inspection_replays_the_exact_positioned_pin_inventory() {
    use fabric_engine::build::fixed_routes_terms::{stored_findings, STORED_FACT};

    let source = project(&allowed(&[STOCK_B]), &[], &specifications());
    let manifest = source.path().join("design.json");
    let design = source.path().join("design.v");
    let ref_archive = tempfile::tempdir().unwrap();
    let ref_built =
        physical::build_archive(&manifest, ref_archive.path(), Default::default(), false).unwrap();
    let (_, ref_db) = physical::open_archive(ref_archive.path()).unwrap();
    let ref_stored = physical::load_primary(&ref_db).unwrap();
    let ref_routes = stored_findings(&ref_stored.model).unwrap().unwrap();
    assert_eq!(
        ref_routes
            .pins
            .pins
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["site/left0/uplink", "site/right0/uplink"]
    );
    let ref_components = placed_bound_components(&ref_stored);
    let ref_constraints = placed_authored_constraints(&ref_stored);
    let ref_fabric = ref_stored.fabric().unwrap();

    for entry in [&design, &manifest] {
        let archive = tempfile::tempdir().unwrap();
        let built =
            physical::build_archive(entry, archive.path(), Default::default(), false).unwrap();
        assert_eq!(built.seal.model_id, ref_built.seal.model_id);
        let (_, db) = physical::open_archive(archive.path()).unwrap();
        let stored = physical::load_primary(&db).unwrap();
        assert!(stored.instances > 1);
        assert_eq!(
            serde_json::to_value(stored.fabric().unwrap()).unwrap(),
            serde_json::to_value(&ref_fabric).unwrap(),
            "{entry:?}"
        );
        let routes = stored_findings(&stored.model).unwrap().unwrap();
        assert_eq!(routes.pins, ref_routes.pins, "{entry:?}");
        fabric_engine::verilog_fixed_routes::validate_persisted(
            &routes.pins,
            &ref_components,
            &ref_constraints,
            &ref_fabric,
        )
        .unwrap();
    }

    let archive = tempfile::tempdir().unwrap();
    physical::build_archive(&manifest, archive.path(), Default::default(), false).unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let mut incomplete = physical::load_primary(&db).unwrap();
    incomplete.model.root_facts.get_mut(STORED_FACT).unwrap()["pins"]["pins"]
        .as_object_mut()
        .unwrap()
        .remove("site/right0/uplink")
        .unwrap();
    let incomplete_routes = stored_findings(&incomplete.model).unwrap().unwrap();
    assert!(fabric_engine::verilog_fixed_routes::validate_persisted(
        &incomplete_routes.pins,
        &ref_components,
        &ref_constraints,
        &ref_fabric,
    )
    .is_err());
}

#[test]
fn source_inspection_declines_representative_only_connector_pins() {
    use fabric_engine::build::fixed_routes_terms::stored_findings;

    let source = stage_repeated_link_requests();
    let file = |name| source.path().join(name);
    let mut devices: Value =
        serde_json::from_slice(&fs::read(file("devices.json")).unwrap()).unwrap();
    let world = specifications()["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|component| component["id"] == "example.site.v1")
        .unwrap()
        .clone();
    devices["components"].as_array_mut().unwrap().push(world);
    fs::write(file("devices.json"), devices.to_string()).unwrap();
    let hdl = fs::read_to_string(file("design.v")).unwrap().replace(
        "module design;",
        "(* rt_spec = \"example.site.v1\" *) module site;",
    );
    fs::write(
        file("design.v"),
        format!("{hdl}\nmodule design; site site(); endmodule\n"),
    )
    .unwrap();
    let constraints = fs::read_to_string(file("constraints.tcl")).unwrap().replace(
        "current_block pair {",
        "current_block pair {\n    set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins host0/nic]",
    );
    fs::write(file("constraints.tcl"), constraints).unwrap();

    let manifest = file("design.json");
    let built_dir = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(&manifest, built_dir.path(), Default::default(), false).unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = physical::rebuild_matching(
        &manifest,
        replay_dir.path(),
        Default::default(),
        &built.seal,
    )
    .unwrap();
    assert_eq!(replayed.model_id, built.seal.model_id);
    let (_, db) = physical::open_archive(built_dir.path()).unwrap();
    let mut saved = physical::load_primary(&db).unwrap();
    let stored = stored_findings(&saved.model).unwrap().unwrap();
    assert_eq!(stored.positions[0].placements, 2);
    assert_eq!(
        stored
            .pins
            .pins
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["site/p0/host0/nic"]
    );
    let classes = producer_fact(&saved, "physical_route_context")
        .unwrap()
        .unwrap();
    assert_eq!(classes["coverage"], "term_placements");
    assert_eq!(classes["pin_count"], "2");
    saved.model.root_facts.remove("fixed_route_pin_classes");
    assert!(producer_fact(&saved, "physical_route_context")
        .unwrap()
        .is_none());
}

fn resolve_instance_terms(
    model: &fabric_model::normalized::Model,
    path: &str,
) -> (
    fabric_model::normalized::TermKey,
    Option<fabric_model::normalized::TermKey>,
) {
    let chain = model.chain_of_path(path).unwrap();
    let mut term = model.root;
    let mut context = 0u32;
    let mut parent = None;
    for ordinal in chain {
        let mut base = term;
        while let Some(orig) = model.terms.get(&base).and_then(|t| t.variant_of) {
            base = orig;
        }
        parent = Some(term);
        let child_base = model.cells_of(base)[ordinal as usize].child;
        context = model
            .child_context(base, context, ordinal, child_base)
            .unwrap_or(0);
        term = model
            .variant_contexts
            .iter()
            .find(|(&vt, ctxs)| {
                model.terms[&vt].variant_of.unwrap_or(vt) == child_base && ctxs.contains(&context)
            })
            .map_or(child_base, |(&vt, _)| vt);
    }
    (term, parent)
}

fn link_requests_for_term(
    stored: &fabric_engine::model_store::StoredModel,
    term: fabric_model::normalized::TermKey,
) -> Option<fabric_engine::verilog_link_requests::LinkRequests> {
    stored
        .graph
        .term_fact(i64::from(term.0), "link_requests")
        .map(|t| serde_json::from_str(t).unwrap())
}

#[test]
fn the_detached_term_repeats_link_requests_with_their_own_origins() {
    use fabric_engine::{model_store, term_graph};

    let source = stage_repeated_link_requests();
    let design = source.path().join("design.v");

    let archive = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(
        &design,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &design,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let stored = model_store::physical::load_primary(&db).unwrap();
    let flat = place_saved_requests(&stored);
    let saved_cells = &stored.model.cells[&stored.model.root];
    let placing_term = saved_cells[0].child;
    assert_eq!(saved_cells[1].child, placing_term);
    assert_eq!(stored.model.placement_counts[&placing_term], 2);
    assert!(term_graph::producer_fact_keys(&stored)
        .iter()
        .any(|key| key == "link_requests"));
    let folded = term_graph::producer_fact(&stored, "link_requests")
        .unwrap()
        .expect("detached inspect lost the per-term link requests");
    let mut expected = flat.clone();
    expected.realizations.truncate(2);
    for request in &mut expected.realizations {
        request.request = request.request.strip_prefix("p0/").unwrap().to_owned();
    }
    assert_eq!(
        folded,
        json!([{"term":placing_term.0, "count":"2", "fact":expected}])
    );
    let exact = link_requests_for_term(&stored, placing_term).unwrap();
    assert_eq!(
        (stored.placements(placing_term).unwrap(), exact),
        (2, expected.clone())
    );
    let mut expanded = expected.clone();
    expanded.realizations = ["p0", "p1"]
        .into_iter()
        .flat_map(|placement| {
            expected
                .realizations
                .iter()
                .cloned()
                .map(move |mut request| {
                    request.request = format!("{placement}/{}", request.request);
                    request
                })
        })
        .collect();
    assert_eq!(expanded, flat);
    assert_eq!(expected.realizations[0].sources[0].line, Some(2));
    assert_eq!(expected.realizations[1].sources[0].line, Some(3));
}

#[test]
fn per_placement_stock_origins_survive_equal_stock_selection() {
    use fabric_engine::model_store;

    let source = stage_repeated_link_requests();
    let design = source.path().join("design.v");
    fs::write(
        source.path().join("constraints.tcl"),
        r#"current_block pair {
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins host0/nic] {*}[get_pins host1/nic]] [get_domains fabric]
    set_property RT_MAX_HOP_COUNT 4 [get_domains fabric]
}
set_property RT_ALLOWED_CABLE_STOCK {lane-shuffle.fiber.v1} [list {*}[get_cells p0/link0] {*}[get_cells p0/link1]]
set_property RT_ALLOWED_CABLE_STOCK {lane-shuffle.fiber.v1} [list {*}[get_cells p1/link0] {*}[get_cells p1/link1]]
"#,
    )
    .unwrap();
    let archive = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(
        &design,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let moved = tempfile::tempdir().unwrap();
    for entry in fs::read_dir(source.path()).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), moved.path().join(entry.file_name())).unwrap();
    }
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &moved.path().join("design.v"),
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    moved.close().unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let saved_cells = &saved.model.cells[&saved.model.root];
    let (p0_term, _) = resolve_instance_terms(&saved.model, &saved_cells[0].name);
    let (p1_term, _) = resolve_instance_terms(&saved.model, &saved_cells[1].name);
    assert_ne!(p0_term, p1_term);
    let mut realized = Vec::new();
    for (cell, child_term) in saved_cells.iter().zip([p0_term, p1_term]) {
        assert_eq!(saved.placements(child_term).unwrap(), 1);
        let fact = link_requests_for_term(&saved, child_term).unwrap();
        for mut request in fact.realizations {
            request.request = format!("{}/{}", cell.name, request.request);
            realized.push(request);
        }
    }
    realized.sort_by(|a, b| a.request.cmp(&b.request));
    assert_eq!(realized.len(), 4);
    assert_eq!(
        realized
            .iter()
            .map(|r| (r.request.as_str(), r.stock.as_str(), r.sources[0].line))
            .collect::<Vec<_>>(),
        vec![
            ("p0/link0", "lane-shuffle.fiber.v1", Some(6)),
            ("p0/link1", "lane-shuffle.fiber.v1", Some(6)),
            ("p1/link0", "lane-shuffle.fiber.v1", Some(7)),
            ("p1/link1", "lane-shuffle.fiber.v1", Some(7)),
        ]
    );
}

fn equivalent_stock_specs() -> Value {
    let mut specs = specifications();
    let components = specs["components"].as_array_mut().unwrap();
    let mut duplicate = components
        .iter()
        .find(|spec| spec["id"] == STOCK_A)
        .unwrap()
        .clone();
    duplicate["id"] = json!(STOCK_B);
    *components
        .iter_mut()
        .find(|spec| spec["id"] == STOCK_B)
        .unwrap() = duplicate;
    specs
}

#[test]
fn equivalent_unranked_stock_choices_build_as_terms_with_the_first_clean_stock() {
    use fabric_engine::model_store;
    let specs = equivalent_stock_specs();
    // Author the alternatives in reverse order. The first canonical stock is A.
    let dir = project(&allowed(&[STOCK_B, STOCK_A]), &[], &specs);
    let entry = dir.path().join("design.v");
    let before = model_store::flat_expansions_on_this_thread();
    let output = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&entry, output.path(), ConstraintMode::Strict, false)
        .unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    dir.close().unwrap();
    assert!(!entry.exists());
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let term = model_store::physical::load_primary(&db).unwrap();
    let resolved = resolved_from_stored(term.clone());
    assert_eq!(selected_stock(&resolved), STOCK_A);
    assert_eq!(resolved.link_requests.realizations[0].request, REQUEST);
    assert_eq!(resolved.resolution.candidates.len(), 1);
    let selected = term
        .model
        .terms
        .keys()
        .flat_map(|term_key| term.model.cells_of(*term_key))
        .find(|cell| cell.name == "link0")
        .unwrap();
    assert_eq!(selected.specification.as_deref(), Some(STOCK_A));
    let binding = &term.bindings.terms[&selected.child];
    assert_eq!(term.bindings.bindings[binding]["specification_id"], STOCK_A);
    let term = term.flat_view().unwrap();
    assert_eq!(
        term.fabric.connections[0].cable_name.as_deref(),
        Some(REQUEST)
    );
    assert_eq!(
        term.fabric.connections[0].length_nm.map(|l| l.nm()),
        Some(5_000_000_000)
    );
}

#[test]
fn distinct_unranked_stocks_publish_the_first_clean_candidate() {
    assert_distinct_named_stock_choice("5000 2000 1000", STOCK_A, &[true]);
}

#[test]
fn a_named_stock_choice_retries_after_exact_connector_reach_rejection() {
    assert_distinct_named_stock_choice("9000 2000 1000", STOCK_B, &[false, true]);
}

fn named_stock_choices_at(right_position: &str) -> tempfile::TempDir {
    let source = project(&allowed(&[STOCK_B, STOCK_A]), &[], &specifications());
    stock_reach_at(source.path(), right_position);
    source
}

fn stock_reach_at(source: &std::path::Path, right_position: &str) {
    let constraints = source.join("constraints.tcl");
    fs::write(
        &constraints,
        fs::read_to_string(&constraints)
            .unwrap()
            .replace("5000 2000 1000", right_position),
    )
    .unwrap();
}

fn assert_distinct_named_stock_choice(right_position: &str, selected: &str, outcomes: &[bool]) {
    let source = named_stock_choices_at(right_position);
    assert_named_stock_resolution(
        source,
        selected,
        outcomes,
        None,
        fabric_model::optical::ConstraintMode::Strict,
    );
}

fn assert_named_stock_resolution(
    source: tempfile::TempDir,
    selected: &str,
    outcomes: &[bool],
    ranks: Option<&[Option<Vec<Vec<u64>>>]>,
    mode: fabric_model::optical::ConstraintMode,
) {
    use fabric_engine::{model_store, term_graph};

    let entry = source.path().join("design.v");
    let before = model_store::flat_expansions_on_this_thread();
    let archive = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(&entry, archive.path(), mode, false).unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    if ranks.is_some() {
        let replay_dir = tempfile::tempdir().unwrap();
        let replayed =
            model_store::physical::rebuild_matching(&entry, replay_dir.path(), mode, &sealed.seal)
                .unwrap();
        assert_eq!(replayed.model_id, sealed.seal.model_id);
        assert_eq!(replayed.sha256, sealed.seal.sha256);
    }
    source.close().unwrap();
    assert!(!entry.exists());
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let loaded = model_store::physical::load_primary(&db).unwrap();
    assert!(loaded.instances > 1);
    assert_eq!(loaded.optical_budgets().unwrap(), sealed.checks.optical);
    let resolved = resolved_from_stored(loaded.clone());
    assert_eq!(selected_stock(&resolved), selected);
    assert_eq!(
        resolved
            .resolution
            .candidates
            .iter()
            .map(|candidate| candidate.feasible)
            .collect::<Vec<_>>(),
        outcomes
    );
    if let Some(ranks) = ranks {
        assert_eq!(
            resolved
                .resolution
                .candidates
                .iter()
                .map(|candidate| candidate.objective_ranks.clone())
                .collect::<Vec<_>>(),
            ranks
        );
        assert!(!resolved.preference_assessments.is_empty());
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    } else {
        assert_eq!(
            resolved
                .resolution
                .candidates
                .last()
                .unwrap()
                .objective_ranks,
            Some(Vec::new())
        );
    }
    let fact = term_graph::producer_fact(&loaded, "link_requests")
        .unwrap()
        .unwrap();
    assert_eq!(fact[0]["count"], "1");
    let mut expected = resolved.link_requests.clone();
    expected.realizations[0].request = "link0".into();
    assert_eq!(fact[0]["fact"], serde_json::to_value(&expected).unwrap());
    let fabric = loaded.fabric().unwrap();
    assert_eq!(fabric.connections.len(), 1);
    assert_eq!(fabric.connections[0].cable_name.as_deref(), Some(REQUEST));
}

#[test]
fn all_named_stock_reach_rejections_match_the_flat_candidate_order() {
    let source = named_stock_choices_at("9000 2000 7000");
    let entry = source.path().join("design.json");
    let out = tempfile::tempdir().unwrap();
    let terms = physical::build_archive(&entry, out.path(), Default::default(), false)
        .err()
        .unwrap();
    let Some(ResolutionFailure::Infeasible(term_outcomes)) = terms.downcast_ref() else {
        panic!("terms did not decide its two authored alternatives: {terms:#}");
    };
    assert_eq!(term_outcomes.len(), 2);
    assert!(term_outcomes.iter().all(|candidate| !candidate.feasible));
    assert!(term_outcomes[0]
        .rejection
        .as_deref()
        .unwrap()
        .contains("physical reach site/link0"));
    assert!(term_outcomes[1]
        .rejection
        .as_deref()
        .unwrap()
        .contains("physical reach site/link0"));
}

#[test]
fn a_named_stock_choice_does_not_claim_another_cables_rejection() {
    let source = named_stock_choices_at("5000 2000 1000");
    let entry = source.path().join("design.v");
    let hdl = HDL
        .replace(
            "(* rt_spec = \"example.site.v1\" *) module site;",
            r#"(* blackbox, rt_spec = "example.stock-a.v1" *)
module fixed_stock(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;"#,
        )
        .replace(
            "link link0(.a(l0), .b(r0));",
            "link link0(.a(l0), .b(r0));
    wire west, east;
    server west0(.uplink(west)); server east0(.uplink(east));
    fixed_stock short(.a(west), .b(east));",
        );
    fs::write(&entry, hdl).unwrap();
    let path = source.path().join("constraints.tcl");
    let script = fs::read_to_string(&path).unwrap()
        + "set_property RT_CONNECTOR_POSITION_MM {1000 2000 2000} [get_pins site/west0/uplink]\n\
           set_property RT_CONNECTOR_POSITION_MM {9000 2000 2000} [get_pins site/east0/uplink]\n";
    fs::write(path, script).unwrap();
    let out = tempfile::tempdir().unwrap();
    let error = physical::build_archive(&entry, out.path(), Default::default(), false)
        .err()
        .unwrap();
    assert!(
        !matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::Infeasible(_))
        ),
        "another cable's hard failure must not be claimed as stock infeasibility: {error:#}"
    );
    assert!(
        message(&error).contains("physical reach site/short"),
        "{error:#}"
    );
}

#[test]
fn a_named_stock_choice_ranks_only_feasible_candidates() {
    let distinct = specifications();
    let equivalent = equivalent_stock_specs();
    for (specs, position, stocks, preference, selected, outcomes, ranks) in [
        (
            &distinct,
            "5000 2000 1000",
            &[STOCK_B, STOCK_A][..],
            [STOCK_B, STOCK_A],
            STOCK_B,
            &[true, true][..],
            vec![Some(vec![vec![1]]), Some(vec![vec![0]])],
        ),
        (
            &distinct,
            "5000 2000 1000",
            &[STOCK_B, STOCK_A],
            [STOCK_A, STOCK_B],
            STOCK_A,
            &[true, true],
            vec![Some(vec![vec![0]]), Some(vec![vec![1]])],
        ),
        (
            &distinct,
            "9000 2000 1000",
            &[STOCK_B, STOCK_A],
            [STOCK_A, STOCK_B],
            STOCK_B,
            &[false, true],
            vec![None, Some(vec![vec![1]])],
        ),
        (
            &equivalent,
            "5000 2000 1000",
            &[STOCK_B, STOCK_A],
            [STOCK_B, STOCK_A],
            STOCK_B,
            &[true, true],
            vec![Some(vec![vec![1]]), Some(vec![vec![0]])],
        ),
        (
            &distinct,
            "5000 2000 1000",
            &[STOCK_A],
            [STOCK_B, STOCK_A],
            STOCK_A,
            &[true],
            vec![Some(vec![vec![1]])],
        ),
    ] {
        let source = project(
            &(allowed(stocks) + &preferred(&preference)),
            &["RT_PREFERRED_CABLE_STOCK"],
            specs,
        );
        stock_reach_at(source.path(), position);
        assert_named_stock_resolution(
            source,
            selected,
            outcomes,
            Some(&ranks),
            fabric_model::optical::ConstraintMode::Strict,
        );
    }
}

#[test]
fn ranked_stock_candidates_preserve_limits_and_authored_errors() {
    let stocks = allowed(&[STOCK_B, STOCK_A]) + &preferred(&[STOCK_A, STOCK_B]);
    let objectives = &["RT_PREFERRED_CABLE_STOCK"];
    let full_domains = json!({"EXTRA": (0..4096).collect::<Vec<i64>>()});
    let error = resolve_project_with_domains(&stocks, objectives, &specifications(), full_domains)
        .err()
        .unwrap();
    assert!(
        matches!(
            error.downcast_ref(),
            Some(ResolutionFailure::ResourceLimit(_))
        ),
        "{error:#}"
    );
    assert!(
        message(&error).contains("cable-stock candidates exceed configured maximum"),
        "{error:#}"
    );

    let source = project(
        &(allowed(&[STOCK_A, STOCK_B]) + &preferred(&["example.zz-unknown.v1"])),
        objectives,
        &specifications(),
    );
    let entry = source.path().join("design.json");
    let out = tempfile::tempdir().unwrap();
    let terms = physical::build_archive(&entry, out.path(), Default::default(), false)
        .err()
        .unwrap();
    assert!(message(&terms).contains("unknown cable stock specification example.zz-unknown.v1"));
}

#[test]
fn scoped_warning_stock_search_keeps_the_first_clean_physical_candidate() {
    use fabric_model::optical::ConstraintMode::Warn;
    let clause = allowed(&[STOCK_B, STOCK_A]).replace(REQUEST, "link0");
    for (specs, position, winner, outcomes) in [
        (
            equivalent_stock_specs(),
            "5000 2000 1000",
            STOCK_A,
            vec![true],
        ),
        (
            specifications(),
            "9000 2000 1000",
            STOCK_B,
            vec![false, true],
        ),
    ] {
        let source = project(&format!("current_block site {{\n{clause}}}\n"), &[], &specs);
        stock_reach_at(source.path(), position);
        assert_named_stock_resolution(source, winner, &outcomes, None, Warn);
    }
}

#[test]
fn an_unknown_later_stock_keeps_its_exact_authored_error() {
    let source = project(
        &allowed(&[STOCK_A, "example.zz-unknown.v1"]),
        &[],
        &specifications(),
    );
    let manifest = source.path().join("design.json");
    let out = tempfile::tempdir().unwrap();
    let terms = physical::build_archive(&manifest, out.path(), Default::default(), false)
        .err()
        .unwrap();
    assert!(message(&terms).contains("unknown cable stock specification example.zz-unknown.v1"));
}

#[test]
fn equivalent_stock_choices_cannot_hide_a_duplicate_authored_id() {
    let dir = project(
        &allowed(&[STOCK_A, STOCK_B, STOCK_A]),
        &[],
        &equivalent_stock_specs(),
    );
    let entry = dir.path().join("design.v");
    let expected = "RT_ALLOWED_CABLE_STOCK requires distinct nonempty alternatives";
    let out = tempfile::tempdir().unwrap();
    let error = physical::build_archive(&entry, out.path(), Default::default(), false)
        .err()
        .unwrap();
    assert!(format!("{error:#}").contains(expected), "{error:#}");
}

#[test]
fn warn_named_stock_search_preserves_the_exact_rejected_short_stock() {
    let source = named_stock_choices_at("9000 2000 1000");
    assert_named_stock_resolution(
        source,
        STOCK_B,
        &[false, true],
        None,
        fabric_model::optical::ConstraintMode::Warn,
    );
}

#[test]
fn two_named_requests_follow_the_shared_stock_candidate_order() {
    for (first_span, feasible, rejected, winner) in [
        (
            8000,
            [false, false, false, true],
            [
                Some("site/link0"),
                Some("site/link0"),
                Some("site/link1"),
                None,
            ],
            [STOCK_B, STOCK_B],
        ),
        (
            4000,
            [false, true, false, true],
            [Some("site/link1"), None, Some("site/link1"), None],
            [STOCK_A, STOCK_B],
        ),
    ] {
        named_stock_product(first_span, feasible, rejected, winner);
    }
}

fn named_stock_product(
    first_span: u64,
    feasible: [bool; 4],
    rejected: [Option<&str>; 4],
    winner: [&str; 2],
) {
    use fabric_engine::model_store;
    let stage = named_stock_product_source([first_span, 8000], true);
    // Two independent pairs inside `site` need per-pair reachability domains for archive publication.
    let constraints = stage.path().join("constraints.tcl");
    let tcl = fs::read_to_string(&constraints).unwrap()
        + "create_network_domain _d0\n\
           set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left0/uplink] [get_pins site/right0/uplink]] [get_domains _d0]\n\
           create_network_domain _d1\n\
           set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left1/uplink] [get_pins site/right1/uplink]] [get_domains _d1]\n";
    fs::write(&constraints, tcl).unwrap();
    let path = stage.path().join("design.json");
    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&path, out.path(), ConstraintMode::Strict, false).unwrap();
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let resolved = resolved_from_stored(saved.clone());
    let candidates = &resolved.resolution.candidates;
    assert_eq!(candidates.len(), 4);
    assert_eq!(
        candidates
            .iter()
            .map(|candidate| candidate.feasible)
            .collect::<Vec<_>>(),
        feasible
    );
    for ((candidate, expected), ranks) in
        candidates
            .iter()
            .zip(rejected)
            .zip([[0, 0], [0, 1], [1, 0], [1, 1]])
    {
        if let Some(expected) = expected {
            assert!(candidate.rejection.as_ref().unwrap().contains(expected));
            assert!(candidate.constraint_failure.is_some());
        } else {
            assert_eq!(
                candidate.objective_ranks.as_deref(),
                Some(&[ranks.to_vec()][..])
            );
        }
    }
    assert_eq!(
        resolved
            .link_requests
            .realizations
            .iter()
            .map(|r| r.stock.as_str())
            .collect::<Vec<_>>(),
        winner,
    );
    assert!(resolved
        .link_requests
        .realizations
        .iter()
        .all(|r| r.sources.len() == 3));
    assert!(!resolved.preference_assessments.is_empty());
    stage.close().unwrap();
    for realized in &resolved.link_requests.realizations {
        let (parent, _) = resolve_instance_terms(&saved.model, "site");
        let local = realized.request.rsplit_once('/').unwrap().1;
        let requests = link_requests_for_term(&saved, parent).unwrap();
        let expected = requests
            .realizations
            .iter()
            .find(|row| row.request == local)
            .unwrap();
        assert_eq!(
            (&expected.stock, &expected.sources),
            (&realized.stock, &realized.sources)
        );
    }
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

fn named_stock_product_source(spans: [u64; 2], ranked: bool) -> tempfile::TempDir {
    const SECOND: &str = "site/link1";
    const THIRD_STOCK: &str = "example.stock-c.v1";

    let mut specs = specifications();
    let components = specs["components"].as_array_mut().unwrap();
    let mut stock = components
        .iter()
        .find(|spec| spec["id"] == STOCK_B)
        .unwrap()
        .clone();
    stock["id"] = json!(THIRD_STOCK);
    stock["facts"]["length"]["value"]["literal"] = json!(12000);
    components.push(stock);

    if spans.iter().any(|&span| span > 9000) {
        let site = components
            .iter_mut()
            .find(|spec| spec["id"] == "example.site.v1")
            .unwrap();
        site["physical_context"]["facility"]["rooms"][0]["bounds"]["max"][0] = json!(20);
    }
    let mut clauses = allowed(&[STOCK_B, STOCK_A]);
    if ranked {
        clauses += &preferred(&[STOCK_A, STOCK_B]);
    }
    let objectives: &[&str] = if ranked {
        &["RT_PREFERRED_CABLE_STOCK"]
    } else {
        &[]
    };
    let shared = format!("set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B} {THIRD_STOCK}}} [concat [get_cells {{{REQUEST}}}] [get_cells {{{SECOND}}}]]\n");
    let stage = project(
        &(shared + &clauses.replace(REQUEST, SECOND) + &clauses),
        objectives,
        &specs,
    );
    let source = stage.path().join("design.v");
    let hdl = HDL.replace(
        "link link0(.a(l0), .b(r0));",
        "link link0(.a(l0), .b(r0));
    wire l1, r1;
    server left1(.uplink(l1)); server right1(.uplink(r1));
    link link1(.a(l1), .b(r1));",
    );
    fs::write(&source, hdl).unwrap();
    let constraints = stage.path().join("constraints.tcl");
    let tcl = fs::read_to_string(&constraints)
        .unwrap()
        .replace("5000 2000 1000", &format!("{} 2000 1000", spans[0] + 1000));
    fs::write(
        constraints,
        tcl + &format!("set_property RT_CONNECTOR_POSITION_MM {{1000 2000 2000}} [get_pins site/left1/uplink]\n\
               set_property RT_CONNECTOR_POSITION_MM {{{} 2000 2000}} [get_pins site/right1/uplink]\n", spans[1]+1000),
    )
    .unwrap();
    stage
}

#[test]
fn several_unranked_named_stocks_keep_exact_hard_rejections() {
    use fabric_engine::model_store;

    for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
        for (spans, first_rejections, winner) in [
            ([4000, 8000], &["site/link1"][..], Some([STOCK_A, STOCK_B])),
            (
                [8000, 8000],
                &["site/link0", "site/link0", "site/link1"][..],
                Some([STOCK_B, STOCK_B]),
            ),
            ([10000, 8000], &["site/link0"; 4][..], None),
        ] {
            let stage = named_stock_product_source(spans, false);
            let constraints = stage.path().join("constraints.tcl");
            let tcl = fs::read_to_string(&constraints).unwrap()
                + "create_network_domain _d0\n\
                   set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left0/uplink] [get_pins site/right0/uplink]] [get_domains _d0]\n\
                   create_network_domain _d1\n\
                   set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left1/uplink] [get_pins site/right1/uplink]] [get_domains _d1]\n";
            fs::write(&constraints, tcl).unwrap();
            let entry = stage.path().join("design.json");

            let before = model_store::flat_expansions_on_this_thread();
            let out = tempfile::tempdir().unwrap();
            let term = model_store::physical::build_archive(&entry, out.path(), mode, false);
            let expected = if let Some(winner) = winner {
                let _ = term.unwrap();
                let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
                let saved = model_store::physical::load_primary(&db).unwrap();
                let resolved = resolved_from_stored(saved);
                assert_eq!(
                    resolved
                        .link_requests
                        .realizations
                        .iter()
                        .map(|r| r.stock.as_str())
                        .collect::<Vec<_>>(),
                    winner
                );
                assert_eq!(
                    resolved.resolution.candidates.len(),
                    first_rejections.len() + 1
                );
                assert!(resolved.resolution.candidates.last().unwrap().feasible);
                stage.close().unwrap();
                resolved.resolution.candidates
            } else {
                let term_error = term.err().expect("every hard choice must reject");
                let Some(ResolutionFailure::Infeasible(actual)) = term_error.downcast_ref() else {
                    panic!("{term_error:#}");
                };
                assert_eq!(actual.len(), first_rejections.len());
                actual.clone()
            };
            for (candidate, target) in expected.iter().zip(first_rejections) {
                assert!(!candidate.feasible);
                assert!(candidate.constraint_failure.is_some());
                assert!(candidate.rejection.as_deref().unwrap().contains(target));
            }
            assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        }
    }
}
#[test]
fn ranked_stock_and_routes_keep_the_physical_choice_tradeoff() {
    use fabric_engine::model_store;

    const ROUTE: &str = "RT_PREFERRED_ROUTE";
    const STOCK: &str = "RT_PREFERRED_CABLE_STOCK";
    let a = ROUTE_A.join(" ");
    let b = ROUTE_B.join(" ");
    let route = format!(
        "set_property RT_ROUTE_POLICY fixed [get_cells {REQUEST}]\n\
         set_property RT_REQUIRED_ROUTE {{{{{b}}} {{{a}}}}} [get_cells {REQUEST}]\n\
         set_property RT_PREFERRED_ROUTE {{{{{b}}} {{{a}}}}} [get_cells {REQUEST}]\n"
    );
    let clauses = allowed(&[STOCK_B, STOCK_A]) + &preferred(&[STOCK_A, STOCK_B]) + &route;
    for (objectives, stock, segments, length) in [
        ([ROUTE, STOCK], STOCK_B, &ROUTE_B[..], 8.0),
        ([STOCK, ROUTE], STOCK_A, &ROUTE_A[..], 4.0),
    ] {
        let source = project(&clauses, &objectives, &specifications());
        let entry = source.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let hold = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &entry,
            hold.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let repeated = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (repeated.model_id, repeated.sha256),
            (sealed.seal.model_id.clone(), sealed.seal.sha256.clone())
        );
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(hold.path()).unwrap();
        let saved_model = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        let resolved = resolved_from_stored(saved_model.clone());
        assert_eq!(selected_stock(&resolved), stock);
        assert_eq!(resolved.resolution.selected_routes[0].segments, segments);
        assert_eq!(
            resolved
                .resolution
                .candidates
                .iter()
                .map(|c| c.feasible)
                .collect::<Vec<_>>(),
            [true, true, false, true]
        );
        for (candidate, segments) in resolved.resolution.candidates.iter().zip([
            &ROUTE_A[..],
            &ROUTE_A[..],
            &ROUTE_B[..],
            &ROUTE_B[..],
        ]) {
            assert_eq!(candidate.routes[0].target, REQUEST);
            assert_eq!(candidate.routes[0].segments, segments);
        }
        let failed = &resolved.resolution.candidates[2];
        assert!(failed.constraint_failure.is_some());
        let reason = failed.rejection.as_deref().unwrap();
        assert!(
            reason.contains("physical route site/link0") && reason.contains("5 m < 8 m"),
            "{reason}"
        );
        let proof =
            model_store::SavedReportModel::from_physical(std::sync::Arc::new(saved_model.clone()))
                .unwrap();
        assert!(
            proof.proves_fixed_route_fact("fixed_routes"),
            "the detached stock/route product must prove the full route report"
        );
        assert!(proof.proves_fixed_route_fact("fixed_route_assignment_classes"));
        let (resolved_term, parent) = resolve_instance_terms(&saved_model.model, REQUEST);
        assert_eq!(
            saved_model.term_specification(resolved_term).unwrap()["id"],
            stock
        );
        let saved = link_requests_for_term(&saved_model, parent.unwrap()).unwrap();
        assert_eq!(saved.realizations[0].stock, stock);
        assert_eq!(
            saved.realizations[0].sources,
            resolved.link_requests.realizations[0].sources
        );
        let name = fabric_engine::build::fixed_routes_terms::STORED_FACT;
        let routes: fabric_engine::build::fixed_routes_terms::StoredRoutes =
            serde_json::from_value(saved_model.model.root_facts[name].clone()).unwrap();
        assert_eq!(routes.findings.routes[0].length_m, Some(length));
        assert_eq!(routes.findings.routes[0].status, "Valid");
        let fabric = saved_model.fabric().unwrap();
        let (routed, _) = fabric_model::fixed_routes::assess(&fabric).unwrap();
        assert_eq!(routed[0].length_m, Some(length));
        assert_eq!(routes.assignments, fabric.cable_route_assignments);
    }
}

#[test]
fn scoped_net_stock_preference_ranks_the_actual_request_candidates() {
    use fabric_engine::model_store;

    for (right, preferred, ranks) in [
        ("5000 2000 1000", [STOCK_B, STOCK_A], [Some(1), Some(0)]),
        ("9000 2000 1000", [STOCK_A, STOCK_B], [None, Some(1)]),
    ] {
        let script = format!(
            "{}\ncurrent_block site {{\n\
            set_property RT_PREFERRED_CABLE_STOCK {{{} {}}} [get_nets l0]\n\
            }}\n",
            allowed(&[STOCK_A, STOCK_B]),
            preferred[0],
            preferred[1],
        );
        let source = project(&script, &["RT_PREFERRED_CABLE_STOCK"], &specifications());
        stock_reach_at(source.path(), right);
        let entry = source.path().join("design.json");

        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(replay.model_id, sealed.seal.model_id);
        assert_eq!(replay.sha256, sealed.seal.sha256);
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert!(saved.instances > 1);
        let resolved = resolved_from_stored(saved.clone());
        assert_eq!(selected_stock(&resolved), STOCK_B);
        assert_eq!(resolved.resolution.candidates.len(), 2);
        for (candidate, rank) in resolved.resolution.candidates.iter().zip(ranks) {
            assert_eq!(candidate.objective_ranks, rank.map(|r| vec![vec![r]]));
            assert_eq!(candidate.feasible, rank.is_some());
            assert_eq!(candidate.constraint_failure.is_none(), rank.is_some());
        }
        let [assessment] = resolved.preference_assessments.as_slice() else {
            panic!("the source authors one scoped installed-stock preference");
        };
        assert_eq!(
            (&*assessment.target, &*assessment.cable),
            ("site/l0", REQUEST)
        );
        let named = producer_fact(&saved, "constrained_net_cables")
            .unwrap()
            .unwrap();
        assert!(named.to_string().contains("link0"), "{named}");
        let proof =
            model_store::SavedReportModel::from_physical(std::sync::Arc::new(saved)).unwrap();
        assert!(proof.proves_fixed_route_fact("fixed_routes"));
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn ranked_stock_retries_on_the_same_authored_fixed_pathway() {
    use fabric_engine::{build::fixed_routes_terms, model_store};
    use fabric_model::optical::ConstraintMode::Strict;

    for (segments, chosen, ranks, length) in [
        (&ROUTE_B[..], STOCK_B, [None, Some(1)], 8.0),
        (&ROUTE_A[..], STOCK_A, [Some(0), Some(1)], 4.0),
    ] {
        let route = format!(
            "set_property RT_ROUTE_POLICY fixed [get_cells {REQUEST}]\n\
             set_property RT_ROUTE_SEGMENTS {{{}}} [get_cells {REQUEST}]\n",
            segments.join(" ")
        );
        let script = allowed(&[STOCK_B, STOCK_A]) + &preferred(&[STOCK_A, STOCK_B]) + &route;
        let source = project(&script, &["RT_PREFERRED_CABLE_STOCK"], &specifications());
        let entry = source.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let scratch = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, scratch.path(), Strict, false).unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let repeated = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (repeated.model_id, repeated.sha256),
            (sealed.seal.model_id.clone(), sealed.seal.sha256.clone())
        );
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(scratch.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        let resolved = resolved_from_stored(saved.clone());
        assert_eq!(selected_stock(&resolved), chosen);
        assert_eq!(resolved.resolution.candidates.len(), ranks.len());
        for (row, rank) in resolved.resolution.candidates.iter().zip(ranks) {
            assert_eq!(row.objective_ranks, rank.map(|rank| vec![vec![rank]]));
            assert_eq!(row.feasible, rank.is_some());
        }
        if let Some(failure) = &resolved.resolution.candidates[0].constraint_failure {
            let [diagnostic] = failure.diagnostics.as_slice() else {
                panic!("one hard route failure: {failure:?}");
            };
            assert!(diagnostic.message.contains("5 m < 8 m"));
            assert_eq!(diagnostic.obligations.len(), 2);
        } else {
            assert_eq!(length, 4.0);
        }
        let (realized_term, _) = resolve_instance_terms(&saved.model, REQUEST);
        assert_eq!(
            saved.term_specification(realized_term).unwrap()["id"],
            chosen
        );
        let routes: fixed_routes_terms::StoredRoutes =
            serde_json::from_value(saved.model.root_facts[fixed_routes_terms::STORED_FACT].clone())
                .unwrap();
        assert_eq!(routes.findings.routes[0].length_m, Some(length));
        let fabric = saved.fabric().unwrap();
        assert_eq!(routes.assignments, fabric.cable_route_assignments);
    }
}

#[test]
fn ranked_stock_keeps_the_order_of_rejections_on_several_fixed_pathways() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode::Strict;

    let source = named_stock_product_source([4000, 4000], true);
    let specs = source.path().join("devices.json");
    let mut document: Value = serde_json::from_slice(&fs::read(&specs).unwrap()).unwrap();
    let site = document["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "example.site.v1")
        .unwrap();
    site["physical_context"]["pathways"][0]["segments"]
        .as_array_mut()
        .unwrap()
        .extend([
            segment("b1x", "l1", "m1", [[1, 2, 2], [1, 2, 4]]),
            segment("b1y", "m1", "n1", [[1, 2, 4], [5, 2, 4]]),
            segment("b1z", "n1", "r1", [[5, 2, 4], [5, 2, 2]]),
        ]);
    fs::write(&specs, document.to_string()).unwrap();
    let constraints = source.path().join("constraints.tcl");
    let mut tcl = fs::read_to_string(&constraints).unwrap();
    // Author the second clause first. The independent assessment still orders
    // the two physical route rejections by their placed cable identity.
    for (target, segments) in [("site/link1", "b1x b1y b1z"), (REQUEST, "b0x b0y b0z")] {
        tcl.push_str(&format!(
            "set_property RT_ROUTE_POLICY fixed [get_cells {target}]
             set_property RT_ROUTE_SEGMENTS {{{segments}}} [get_cells {target}]
"
        ));
    }
    tcl.push_str(
        "create_network_domain _d0\n\
         set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left0/uplink] [get_pins site/right0/uplink]] [get_domains _d0]\n\
         create_network_domain _d1\n\
         set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left1/uplink] [get_pins site/right1/uplink]] [get_domains _d1]\n",
    );
    fs::write(&constraints, tcl).unwrap();

    let entry = source.path().join("design.json");
    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&entry, out.path(), Strict, false).unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let stored = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    let resolved = resolved_from_stored(stored.clone());
    let candidates = &resolved.resolution.candidates;
    assert_eq!(candidates.len(), 4);
    for (row, cable) in candidates
        .iter()
        .zip(["site/link0", "site/link0", "site/link1"])
    {
        assert!(!row.feasible);
        assert!(row
            .rejection
            .as_deref()
            .unwrap()
            .starts_with(&format!("physical route {cable}:")));
    }
    assert_eq!(candidates[3].objective_ranks, Some(vec![vec![1, 1]]));
    assert!(resolved
        .link_requests
        .realizations
        .iter()
        .all(|link| link.stock == STOCK_B));
    for target in [REQUEST, "site/link1"] {
        let (instance_term, _) = resolve_instance_terms(&stored.model, target);
        assert_eq!(
            stored.term_specification(instance_term).unwrap()["id"],
            STOCK_B
        );
    }
}

#[test]
fn a_fixed_pathway_that_no_stock_fits_retains_the_ordered_typed_failures() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode::Strict;

    let mut specs = specifications();
    let stock = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == STOCK_B)
        .unwrap();
    stock["facts"]["length"]["value"]["literal"] = json!(7000);
    let route = format!(
        "set_property RT_ROUTE_POLICY fixed [get_cells {REQUEST}]\n\
         set_property RT_ROUTE_SEGMENTS {{{}}} [get_cells {REQUEST}]\n",
        ROUTE_B.join(" ")
    );
    let tcl = allowed(&[STOCK_B, STOCK_A]) + &preferred(&[STOCK_A, STOCK_B]) + &route;
    let input = project(&tcl, &["RT_PREFERRED_CABLE_STOCK"], &specs);
    let entry = input.path().join("design.json");

    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    let actual = model_store::physical::build_archive(&entry, out.path(), Strict, false)
        .err()
        .unwrap();
    let Some(ResolutionFailure::Infeasible(actual_candidates)) = actual.downcast_ref() else {
        panic!("the normalized compiler must decide both candidates: {actual:#}");
    };
    assert_eq!(actual_candidates.len(), 2);
    for (row, short) in actual_candidates.iter().zip(["5 m < 8 m", "7 m < 8 m"]) {
        assert!(row.rejection.as_deref().unwrap().contains(short));
        assert!(row.constraint_failure.is_some());
    }
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn one_required_route_keeps_both_ranked_and_first_clean_stock_histories() {
    use fabric_engine::{build::fixed_routes_terms, model_store, term_graph};
    use fabric_model::optical::ConstraintMode::Strict;

    for (route, long) in [(&ROUTE_A[..], false), (&ROUTE_B[..], true)] {
        for ranked in [false, true] {
            let mut script = allowed(&[STOCK_A, STOCK_B]) + &required_route(route);
            let objective = if ranked {
                script.push_str(&preferred(&[STOCK_A, STOCK_B]));
                &["RT_PREFERRED_CABLE_STOCK"][..]
            } else {
                &[][..]
            };
            let source = project(&script, objective, &specifications());
            let entry = source.path().join("design.json");
            let stock = if long { STOCK_B } else { STOCK_A };
            let feasible = if long {
                &[false, true][..]
            } else if ranked {
                &[true, true][..]
            } else {
                &[true][..]
            };

            let before = model_store::flat_expansions_on_this_thread();
            let archive = tempfile::tempdir().unwrap();
            let sealed =
                model_store::physical::build_archive(&entry, archive.path(), Strict, false)
                    .unwrap();
            let replay_dir = tempfile::tempdir().unwrap();
            let replay = model_store::physical::rebuild_matching(
                &entry,
                replay_dir.path(),
                Strict,
                &sealed.seal,
            )
            .unwrap();
            assert_eq!(
                (&replay.model_id, &replay.sha256),
                (&sealed.seal.model_id, &sealed.seal.sha256)
            );
            source.close().unwrap();

            let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
            let saved = model_store::physical::load_primary(&db).unwrap();
            assert_eq!(model_store::flat_expansions_on_this_thread(), before);
            let resolved = resolved_from_stored(saved.clone());
            assert_eq!(selected_stock(&resolved), stock);
            assert_eq!(resolved.resolution.selected_routes[0].segments, route);
            assert_eq!(
                resolved
                    .resolution
                    .candidates
                    .iter()
                    .map(|candidate| candidate.feasible)
                    .collect::<Vec<_>>(),
                feasible
            );
            if long {
                let failure = resolved.resolution.candidates[0]
                    .constraint_failure
                    .as_ref()
                    .unwrap();
                assert_eq!(failure.diagnostics.len(), 1);
                assert_eq!(failure.diagnostics[0].obligations.len(), 2);
                assert!(failure.diagnostics[0].message.contains("5 m < 8 m"));
            }
            let routes = fixed_routes_terms::stored_findings(&saved.model)
                .unwrap()
                .unwrap();
            assert_eq!(
                routes.findings.routes[0].length_m,
                Some(if long { 8.0 } else { 4.0 })
            );
            let report = fixed_routes_terms::recheck(&saved.model).unwrap();
            assert_eq!(report, routes.findings);
            let fact = term_graph::producer_fact(&saved, "link_requests")
                .unwrap()
                .unwrap();
            assert_eq!(fact[0]["fact"]["realizations"][0]["stock"], stock);
            if ranked {
                assert!(!resolved.preference_assessments.is_empty());
            }
            let fabric = saved.fabric().unwrap();
            assert_eq!(routes.assignments, fabric.cable_route_assignments);
        }
    }
}

#[test]
fn one_stock_objective_ranks_every_permitted_route_and_stock() {
    use fabric_engine::{build::fixed_routes_terms, model_store};
    use fabric_model::optical::ConstraintMode::Strict;

    let required = required_route(&ROUTE_B).replace("{{b0x b0y b0z}}", "{{a0x a0y} {b0x b0y b0z}}");
    for (preferred_stocks, selected, short_rank, long_rank) in [
        ([STOCK_A, STOCK_B], STOCK_A, 0, 1),
        ([STOCK_B, STOCK_A], STOCK_B, 1, 0),
    ] {
        let clauses = allowed(&[STOCK_A, STOCK_B]) + &preferred(&preferred_stocks) + &required;
        let source = project(&clauses, &["RT_PREFERRED_CABLE_STOCK"], &specifications());
        let entry = source.path().join("design.json");
        let before = model_store::flat_expansions_on_this_thread();
        let hold = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, hold.path(), Strict, false).unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let repeated = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&sealed.seal.model_id, &sealed.seal.sha256),
            (&repeated.model_id, &repeated.sha256)
        );
        source.close().unwrap();

        let (_, db) = model_store::physical::open_archive(hold.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        let resolved = resolved_from_stored(saved.clone());
        assert_eq!(selected_stock(&resolved), selected);
        assert_eq!(resolved.resolution.selected_routes[0].segments, ROUTE_A);
        assert!(resolved.resolution.route_preference_assessments.is_empty());
        let rows = &resolved.resolution.candidates;
        assert_eq!(rows.len(), 4);
        for (candidate, (route, rank)) in rows.iter().zip([
            (&ROUTE_A[..], Some(short_rank)),
            (&ROUTE_A[..], Some(long_rank)),
            (&ROUTE_B[..], None),
            (&ROUTE_B[..], Some(long_rank)),
        ]) {
            assert_eq!(candidate.routes[0].segments, route);
            assert_eq!(candidate.objective_ranks, rank.map(|rank| vec![vec![rank]]));
            assert_eq!(candidate.feasible, rank.is_some());
        }
        assert!(rows[2].rejection.as_deref().unwrap().contains("5 m < 8 m"));
        assert_eq!(
            rows[2].constraint_failure.as_ref().unwrap().diagnostics[0]
                .obligations
                .len(),
            2
        );
        let route = fixed_routes_terms::stored_findings(&saved.model)
            .unwrap()
            .unwrap();
        assert_eq!(route.findings.routes[0].length_m, Some(4.0));
        let fabric = saved.fabric().unwrap();
        assert_eq!(route.assignments, fabric.cable_route_assignments);
    }
}

#[test]
fn ranked_rack_and_port_choices_share_the_actual_cable_reach() {
    use fabric_engine::model_store;

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/ranked-rack-pool");
    let stage = tempfile::tempdir().unwrap();
    for file in ["design.v", "design.json", "constraints.tcl", "devices.json"] {
        fs::copy(fixture.join(file), stage.path().join(file)).unwrap();
    }
    let entry = stage.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&entry).unwrap()).unwrap();
    for (order, winner) in [
        (["RT_PREFERRED_RACK_U", "RT_PREFERRED_PORT"], ("p1", 1)),
        (["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U"], ("p0", 3)),
    ] {
        manifest["objectives"] = json!(order);
        fs::write(&entry, manifest.to_string()).unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        let resolution: ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        let choice = |row: &fabric_engine::verilog_resolution::CandidateOutcome| {
            (
                row.ports[0].terminal.clone(),
                row.placements[0].start_u,
                row.feasible,
            )
        };
        assert_eq!(
            resolution.candidates.iter().map(choice).collect::<Vec<_>>(),
            [
                (("p0".to_owned()), 1, false),
                (("p0".to_owned()), 3, true),
                (("p1".to_owned()), 1, true),
                (("p1".to_owned()), 3, false)
            ]
        );
        assert_eq!(
            (
                resolution.selected_ports[0].terminal.as_str(),
                resolution.selected_placements[0].start_u
            ),
            winner
        );
        for (index, length) in [(0, "116.107709 mm"), (3, "116.56762 mm")] {
            let row = &resolution.candidates[index];
            let rejection = row.rejection.as_deref().unwrap();
            assert!(row.constraint_failure.is_some(), "{rejection}");
            assert!(
                rejection.contains(length) && rejection.contains("physical reach site/cable"),
                "{rejection}"
            );
        }
    }
}

#[test]
fn coupled_mixed_parameter_and_block_scoped_link_requests_match_flat_oracle() {
    use fabric_model::optical::ConstraintMode;

    // 1. Multi-value parameter_domains + link_request, and Device + Stock coupled product.
    for with_device in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut specs = specifications();
        let mut srv_a = specs["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        srv_a["id"] = json!("example.server-fast.v1");
        specs["components"].as_array_mut().unwrap().push(srv_a);
        let mut srv_fiber = specs["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == STOCK_A)
            .unwrap()
            .clone();
        srv_fiber["id"] = json!("example.fiber0.v1");
        specs["components"].as_array_mut().unwrap().push(srv_fiber);
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();

        let dev_choice = if with_device {
            "if (DEV==0) begin : sw rt_server_a left(.uplink(l)); end else begin : sw rt_server_b left(.uplink(l)); end"
        } else {
            "server left(.uplink(l));"
        };
        let dev_mod = if with_device {
            "(* blackbox, rt_spec=\"example.server.v1\" *) module rt_server_a(inout wire uplink); endmodule\n\
             (* blackbox, rt_spec=\"example.server-fast.v1\" *) module rt_server_b(inout wire uplink); endmodule\n"
        } else {
            ""
        };
        fs::write(
            dir.path().join("design.v"),
            format!(
                r#"(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
{dev_mod}(* rt_spec = "example.site.v1" *) module site #(parameter DEV=0);
  wire l, r;
  {dev_choice}
  server right(.uplink(r));
  link_req link0(.a(l), .b(r));
endmodule
module design #(parameter DEV=0, parameter EXTRA=1);
  site #(.DEV(DEV)) site();
endmodule
"#
            ),
        )
        .unwrap();
        let domains = if with_device {
            json!({"DEV": [0, 1]})
        } else {
            json!({"EXTRA": [1, 2]})
        };
        let objectives = if with_device {
            json!(["RT_PREFERRED_DEVICE", "RT_PREFERRED_CABLE_STOCK"])
        } else {
            json!(["RT_PREFERRED_CABLE_STOCK"])
        };
        let tcl = if with_device {
            // Note: `left` is inside `sw` generate block in `with_device`; place positions on `site/sw/left`.
            format!(
                "set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/sw/left/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/right/uplink]\n\
                 set_property RT_ALLOWED_DEVICES {{example.server.v1 example.server-fast.v1}} [get_cells site/sw/left]\n\
                 set_property RT_PREFERRED_DEVICE {{example.server-fast.v1 example.server.v1}} [get_cells site/sw/left]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/link0]\n"
            )
        } else {
            format!(
                "set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/left/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/right/uplink]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/link0]\n"
            )
        };
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "parameter_domains": domains, "objectives": objectives
            })
            .to_string(),
        )
        .unwrap();
        let saved = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert_eq!(place_saved_requests(&saved).realizations[0].stock, STOCK_B);
    }

    // 2. Port + Stock coupled product.
    {
        let dir = tempfile::tempdir().unwrap();
        let mut specs = specifications();
        let comps = specs["components"].as_array_mut().unwrap();
        let mut sw = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        sw["id"] = json!("example.sw-mid.v1");
        sw["kind"] = json!("switch");
        sw["switch_tier"] = json!("leaf");
        let p0 = sw["terminals"][0].clone();
        let mut m0 = p0.clone();
        m0["id"] = json!("m0");
        m0["logical_index"] = json!(1);
        let mut m1 = p0.clone();
        m1["id"] = json!("m1");
        m1["logical_index"] = json!(2);
        sw["interfaces"]["mgmt"] = json!({"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["m0","m1"]}});
        sw["terminals"]
            .as_array_mut()
            .unwrap()
            .extend([m0.clone(), m1.clone()]);
        comps.push(sw);
        let mut srv_m = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        srv_m["id"] = json!("example.server-mgmt.v1");
        m0["logical_index"] = json!(0);
        m1["logical_index"] = json!(1);
        srv_m["interfaces"] = json!({"mgmt":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["m0"]}}});
        srv_m["terminals"] = json!([m0]);
        comps.push(srv_m);
        let mut srv_fiber = comps.iter().find(|c| c["id"] == STOCK_A).unwrap().clone();
        srv_fiber["id"] = json!("example.fiber0.v1");
        comps.push(srv_fiber);
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-mid.v1" *) module sw_mid(inout wire uplink, mgmt); endmodule
(* blackbox, rt_spec = "example.server-mgmt.v1" *) module server_mgmt(inout wire mgmt); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.fiber0.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire l, r, ml, mr;
  server left(.uplink(l));
  sw_mid right(.uplink(r), .mgmt(ml));
  server_mgmt leaf_m(.mgmt(mr));
  link_req link0(.a(l), .b(r));
  fiber mlink(.a(ml), .b(mr));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/left/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/right/uplink]\n\
                 set_property RT_PREFERRED_PORT {{m1 m0}} [get_pins site/right/mgmt]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/link0]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let saved = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert_eq!(place_saved_requests(&saved).realizations[0].stock, STOCK_B);
    }

    // 3. 3-objective Rack + Route + Stock coupled product.
    {
        let dir = tempfile::tempdir().unwrap();
        let mut specs = specifications();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        specs["components"].as_array_mut().unwrap().extend([
            json!({"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
                   "facts":{"rack_units":{"value":{"literal":6},"unit":"rack_units"}}}),
        ]);
        for c in specs["components"].as_array_mut().unwrap().iter_mut() {
            if c["id"] == "example.server.v1" {
                c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
            }
        }
        let mut srv_fiber = specs["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == STOCK_A)
            .unwrap()
            .clone();
        srv_fiber["id"] = json!("example.fiber0.v1");
        specs["components"].as_array_mut().unwrap().push(srv_fiber);
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire l, r);
  server left0(.uplink(l)), right0(.uplink(r));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire l, r;
  rack_mod rack(.l(l), .r(r));
  link_req link0(.a(l), .b(r));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/rack/left0/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/rack/right0/uplink]\n\
                 set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/rack/left0]\n\
                 set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/rack/left0]\n\
                 set_property RT_RACK_U 5 [get_cells site/rack/right0]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/link0]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/link0]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/link0]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let saved = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert!(!place_saved_requests(&saved).realizations.is_empty());
    }

    // 4. Block-scoped repeated parents + ClauseTarget::Set link_request stocks.
    for use_set in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            specifications().to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
module pair;
  wire l, r;
  server left(.uplink(l)), right(.uplink(r));
  link_req link0(.a(l), .b(r));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  pair p0();
  pair p1();
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        let target = if use_set {
            "[get_cells -glob {link*}]"
        } else {
            "[get_cells link0]"
        };
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "create_network_domain d0\n\
                 set_property RT_REACHABILITY_TERMINALS [list {{*}}[get_pins site/p0/left/uplink] {{*}}[get_pins site/p0/right/uplink]] [get_domains d0]\n\
                 create_network_domain d1\n\
                 set_property RT_REACHABILITY_TERMINALS [list {{*}}[get_pins site/p1/left/uplink] {{*}}[get_pins site/p1/right/uplink]] [get_domains d1]\n\
                 current_block pair {{\n\
                   set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins left/uplink]\n\
                   set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins right/uplink]\n\
                   set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} {target}\n\
                   set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} {target}\n\
                 }}\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let saved = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert_eq!(place_saved_requests(&saved).realizations.len(), 2);
    }
}

fn verify_coupled_parity_and_store(entry: &Path, mode: fabric_model::optical::ConstraintMode) {
    let _ = verify_coupled_parity_returning(entry, mode);
}

#[test]
fn defect_1_warn_latency_warning_count_matches_flat_and_verifies_in_model_store() {
    use fabric_engine::model_store;

    // 1. Warn mode with RT_REQUIRED_ROUTE + RT_PREFERRED_ROUTE + violated RT_MAX_LATENCY_PS
    //    (optical budgets pass with 0 warnings; latency warns with 1 warning).
    let mut specs = specifications();
    for c in specs["components"].as_array_mut().unwrap().iter_mut() {
        if c["kind"] == "cable" {
            c["source"]["title"] = json!("Configured fixture cable");
            c["cable"]["propagation_delay"] = json!({
                "value": {"literal": 5000},
                "unit": "picoseconds_per_meter"
            });
        }
    }
    let dir = project(
        "create_network_domain d0\n\
         set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left0/uplink] [get_pins site/right0/uplink]] [get_domains d0]\n\
         set_property RT_MAX_LATENCY_PS 1 [get_domains d0]\n\
         set_property RT_ALLOWED_CABLE_STOCK {example.stock-a.v1} [get_cells site/link0]\n\
         set_property RT_ROUTE_POLICY fixed [get_cells site/link0]\n\
         set_property RT_REQUIRED_ROUTE {{a0x a0y} {b0x b0y b0z}} [get_cells site/link0]\n\
         set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells site/link0]\n",
        &["RT_PREFERRED_ROUTE"],
        &specs,
    );
    let entry = dir.path().join("design.json");
    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Warn, false)
            .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = model_store::physical::rebuild_matching(
        &entry,
        replay_dir.path(),
        ConstraintMode::Warn,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replayed.model_id, &replayed.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let selected = saved.producer["resolution"]["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["feasible"].as_bool() == Some(true))
        .unwrap();
    assert!(selected["constraint_warnings"].as_u64().unwrap() > 0);
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn defect_2_and_3_coupled_objectives_and_three_way_rack_mode_stock_verify() {
    use fabric_model::optical::ConstraintMode;

    // 1. Defect 3 (`probe_5b`): 3-way Rack + Mode + Stock coupled search & physical archive check.
    {
        let dir = tempfile::tempdir().unwrap();
        let mut specs = specifications();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        specs["components"].as_array_mut().unwrap().push(json!({
            "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
            "facts":{"rack_units":{"value":{"literal":6},"unit":"rack_units"}}
        }));
        for c in specs["components"].as_array_mut().unwrap().iter_mut() {
            if c["id"] == "example.server.v1" || c["id"] == STOCK_A || c["id"] == STOCK_B {
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(|t| {
                        t["modes"] = json!(["eth100", "eth200"]);
                    });
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
            }
        }
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire l, r);
  server left0(.uplink(l)), right0(.uplink(r));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire l, r;
  rack_mod rack(.l(l), .r(r));
  link_req link0(.a(l), .b(r));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/rack/left0/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/rack/right0/uplink]\n\
                 set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/rack/left0]\n\
                 set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/rack/left0]\n\
                 set_property RT_RACK_U 5 [get_cells site/rack/right0]\n\
                 set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/l]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/link0]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_and_store(&entry, ConstraintMode::Strict);
    }

    // 2. Defect 2 (`probe_4`): Device + Port + Route + Stock (separate routed fiber + link_request).
    {
        let dir = tempfile::tempdir().unwrap();
        let mut specs = specifications();
        let comps = specs["components"].as_array_mut().unwrap();
        let mut srv_b = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        srv_b["id"] = json!("example.server-b.v1");
        comps.push(srv_b);

        let mut sw = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        sw["id"] = json!("example.sw-mid.v1");
        sw["kind"] = json!("switch");
        sw["switch_tier"] = json!("leaf");
        let u0 = json!({"id":"u0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"});
        let m0 = json!({"id":"m0","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"});
        let m1 = json!({"id":"m1","logical_index":2,"modes":["eth100"],"connector":"LcDuplex"});
        sw["interfaces"] = json!({
            "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["u0"]}},
            "mgmt":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["m0","m1"]}}
        });
        sw["terminals"] = json!([u0, m0, m1]);
        comps.push(sw);

        let mut fiber = comps.iter().find(|c| c["id"] == STOCK_A).unwrap().clone();
        fiber["id"] = json!("example.fiber0.v1");
        comps.push(fiber);

        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-mid.v1" *) module sw_mid(inout wire uplink, mgmt); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.fiber0.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire l, r, ml, mr, fl, fr;
  server left(.uplink(l));
  sw_mid right(.uplink(r), .mgmt(ml));
  server leaf_m(.uplink(mr));
  server leaf_fl(.uplink(fl));
  server leaf_fr(.uplink(fr));
  link_req link0(.a(l), .b(r));
  fiber mlink(.a(ml), .b(mr));
  fiber fcable(.a(fl), .b(fr));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/left/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/right/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/leaf_fl/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/leaf_fr/uplink]\n\
                 set_property RT_ALLOWED_DEVICES {{example.server.v1 example.server-b.v1}} [get_cells site/left]\n\
                 set_property RT_PREFERRED_DEVICE {{example.server-b.v1 example.server.v1}} [get_cells site/left]\n\
                 set_property RT_PREFERRED_PORT {{m1 m0}} [get_pins site/right/mgmt]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/fcable]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/fcable]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/fcable]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/link0]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_DEVICE", "RT_PREFERRED_PORT", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_and_store(&entry, ConstraintMode::Strict);
    }

    // 3. Defect 2 (`probe_6`): Rack + Port + Mode coupled search & physical archive check.
    {
        let dir = tempfile::tempdir().unwrap();
        let mut specs = specifications();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let comps = specs["components"].as_array_mut().unwrap();
        comps.push(json!({
            "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
            "facts":{"rack_units":{"value":{"literal":6},"unit":"rack_units"}}
        }));
        let mut sw = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        sw["id"] = json!("example.sw-pool.v1");
        sw["kind"] = json!("switch");
        sw["switch_tier"] = json!("leaf");
        sw["interfaces"] = json!({
            "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["p0","p1"]}}
        });
        sw["terminals"] = json!([
            {"id":"p0","logical_index":0,"modes":["eth100","eth200"],"connector":"LcDuplex"},
            {"id":"p1","logical_index":1,"modes":["eth100","eth200"],"connector":"LcDuplex"}
        ]);
        sw["modes"] = json!([
            {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
            {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":2}}
        ]);
        comps.push(sw);
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" || c["id"] == STOCK_A {
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(|t| {
                        t["modes"] = json!(["eth100", "eth200"]);
                    });
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":2}}
                ]);
            }
        }
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-pool.v1" *) module sw_pool(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire l, r);
  server left0(.uplink(l));
  sw_pool right0(.uplink(r));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire l, r;
  rack_mod rack(.l(l), .r(r));
  cable_a c0(.a(l), .b(r));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_ALLOWED_RACK_U {1 3} [get_cells site/rack/left0]\n\
             set_property RT_PREFERRED_RACK_U {3 1} [get_cells site/rack/left0]\n\
             set_property RT_RACK_U 5 [get_cells site/rack/right0]\n\
             set_property RT_PREFERRED_PORT {p1 p0} [get_pins site/rack/right0/uplink]\n\
             set_property RT_PREFERRED_MODE {eth200 eth100} [get_nets site/r]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_and_store(&entry, ConstraintMode::Strict);
    }

    // 4. Defect 2 (`probe_11` & `probe_11b`): Port + Isolation (with ordinal > 0 and multi-hop
    //    neutral wrapper `NicController` inside `Computer`).
    for multi_hop in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut specs = specifications();
        let comps = specs["components"].as_array_mut().unwrap();

        let mut nic_ctrl = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        nic_ctrl["id"] = json!("example.nic-ctrl.v1");
        nic_ctrl["kind"] = json!("nic_controller");
        nic_ctrl["interfaces"] = json!({
            "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["n0","n1"]}}
        });
        nic_ctrl["terminals"] = json!([
            {"id":"n0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"n1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"}
        ]);
        nic_ctrl.as_object_mut().unwrap().remove("facts");
        comps.push(nic_ctrl);

        let mut host = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        host["id"] = json!("example.host-wrap.v1");
        if multi_hop {
            host["interfaces"] = json!({
                "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["u_exp"]}}
            });
            host["terminals"] = json!([{
                "id":"u_exp","logical_index":0,"modes":["eth100"],"connector":"LcDuplex",
                "export":{"instance":["cage","nic"],"interface":"uplink","bit":0}
            }]);
        }
        comps.push(host);

        let mut sw = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        sw["id"] = json!("example.sw-iso.v1");
        sw["kind"] = json!("switch");
        sw["switch_tier"] = json!("leaf");
        sw["interfaces"] = json!({
            "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
            "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}},
            "p_b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pb0"]}},
            "p_b_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pb_out"]}}
        });
        sw["terminals"] = json!([
            {"id":"pa0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa_out","logical_index":2,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pb0","logical_index":3,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pb_out","logical_index":4,"modes":["eth100"],"connector":"LcDuplex"}
        ]);
        comps.push(sw);
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();

        let (hdl, tcl) = if multi_hop {
            (
                r#"(* blackbox, rt_spec = "example.nic-ctrl.v1" *) module nic(inout wire uplink); endmodule
module cage(inout wire uplink); nic nic(.uplink(uplink)); endmodule
(* rt_spec = "example.host-wrap.v1" *) module host_wrap(inout wire uplink); cage cage(.uplink(uplink)); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out, p_b, p_b_out); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra, lb, sb, sb_out, rb;
  host_wrap left_a(.uplink(la));
  host_wrap right_a(.uplink(ra));
  host_wrap left_b(.uplink(lb));
  host_wrap right_b(.uplink(rb));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out), .p_b(sb), .p_b_out(sb_out));
  cable_a c_la(.a(la), .b(sa));
  cable_a c_ra(.a(sa_out), .b(ra));
  cable_a c_lb(.a(lb), .b(sb));
  cable_a c_rb(.a(sb_out), .b(rb));
endmodule
module design; site site(); endmodule
"#,
                "create_network_domain plane0\n\
                 set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left_a/uplink] [get_pins site/right_a/uplink]] [get_domains plane0]\n\
                 create_network_domain plane1\n\
                 set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left_b/uplink] [get_pins site/right_b/uplink]] [get_domains plane1]\n\
                 set_property RT_PLANE_FROM_DOMAIN [get_domains plane0] [create_plane plane0]\n\
                 set_property RT_PLANE_FROM_DOMAIN [get_domains plane1] [create_plane plane1]\n\
                 set c [create_contract independent_planes]\n\
                 set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $c\n\
                 set_property RT_CONTRACT_DISJOINT {switch} $c\n\
                 set_property RT_CONTRACT_SEVERITY warning $c\n\
                 set_property RT_PREFERRED_PORT {n1 n0} [get_pins site/left_a/cage/nic/uplink]\n\
                 set_property RT_PREFERRED_PORT {pa1 pa0} [get_pins site/sw_a/p_a]\n",
            )
        } else {
            (
                r#"(* blackbox, rt_spec = "example.host-wrap.v1" *) module host_wrap(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out, p_b, p_b_out); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra, lb, sb, sb_out, rb;
  host_wrap left_a(.uplink(la));
  host_wrap right_a(.uplink(ra));
  host_wrap left_b(.uplink(lb));
  host_wrap right_b(.uplink(rb));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out), .p_b(sb), .p_b_out(sb_out));
  cable_a c_la(.a(la), .b(sa));
  cable_a c_ra(.a(sa_out), .b(ra));
  cable_a c_lb(.a(lb), .b(sb));
  cable_a c_rb(.a(sb_out), .b(rb));
endmodule
module design; site site(); endmodule
"#,
                "create_network_domain plane0\n\
                 set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left_a/uplink] [get_pins site/right_a/uplink]] [get_domains plane0]\n\
                 create_network_domain plane1\n\
                 set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left_b/uplink] [get_pins site/right_b/uplink]] [get_domains plane1]\n\
                 set_property RT_PLANE_FROM_DOMAIN [get_domains plane0] [create_plane plane0]\n\
                 set_property RT_PLANE_FROM_DOMAIN [get_domains plane1] [create_plane plane1]\n\
                 set c [create_contract independent_planes]\n\
                 set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $c\n\
                 set_property RT_CONTRACT_DISJOINT {switch} $c\n\
                 set_property RT_CONTRACT_SEVERITY warning $c\n\
                 set_property RT_PREFERRED_PORT {pa1 pa0} [get_pins site/sw_a/p_a]\n",
            )
        };
        fs::write(dir.path().join("design.v"), hdl).unwrap();
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_and_store(&entry, ConstraintMode::Strict);
    }

    // 5. Defect 2 (`probe_12`): Warn mode with Device + Port (early-aborted outer candidate +
    //    optical/latency warning).
    {
        let dir = tempfile::tempdir().unwrap();
        let mut specs = specifications();
        let comps = specs["components"].as_array_mut().unwrap();
        let mut bad_srv = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        bad_srv["id"] = json!("example.server-bad.v1");
        bad_srv["terminals"][0]["modes"] = json!(["infiniband400"]);
        bad_srv["modes"] = json!([{
            "id":"infiniband400","protocol":"infiniband","rate_bps":{"literal":400000000000u64},"lanes":{"literal":4}
        }]);
        comps.push(bad_srv);

        let mut sw = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        sw["id"] = json!("example.sw-pool.v1");
        sw["kind"] = json!("switch");
        sw["switch_tier"] = json!("leaf");
        sw["interfaces"] = json!({
            "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["p0","p1"]}}
        });
        sw["terminals"] = json!([
            {"id":"p0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"p1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"}
        ]);
        comps.push(sw);
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-pool.v1" *) module sw_pool(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire l, r;
  server left(.uplink(l));
  sw_pool right(.uplink(r));
  cable_a c0(.a(l), .b(r));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "create_network_domain d0\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/left/uplink] [get_pins site/right/uplink]] [get_domains d0]\n\
             set_property RT_MAX_LATENCY_PS 1 [get_domains d0]\n\
             set_property RT_ALLOWED_DEVICES {example.server-bad.v1 example.server.v1} [get_cells site/left]\n\
             set_property RT_PREFERRED_DEVICE {example.server-bad.v1 example.server.v1} [get_cells site/left]\n\
             set_property RT_PREFERRED_PORT {p1 p0} [get_pins site/right/uplink]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_DEVICE", "RT_PREFERRED_PORT"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_and_store(&entry, ConstraintMode::Warn);
    }
}

#[test]
fn defect_5_folded_rack_u_1024_and_folded_routes_1024_ordinal_gt_0_and_tamper() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;

    // 1. N = 1024 folded RackU:
    //    (a) ClauseTarget::Name inside repeated row,
    //    (b) ClauseTarget::Set at root with ordinal > 0 (U 1 overlaps pinned sibling -> U 5 wins),
    //    (c) Mixed root pin (r[0] pinned to U 1) + Set (r[*] allowed {1 5}),
    //    plus SQLite tamper rejection on folded_rack_unit_weights and rack_unit_choice_clauses.
    let rack_specs = || {
        let mut specs = specifications();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        specs["components"].as_array_mut().unwrap().extend([
            json!({"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
                   "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}}),
        ]);
        for c in specs["components"].as_array_mut().unwrap().iter_mut() {
            if c["id"] == "example.server.v1" {
                c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
            }
        }
        specs
    };

    // 1a & 1b: Name inside repeated rack_mod AND Set at root, both ordinal > 0 (`U 1` overlaps -> `U 5` wins).
    for use_set in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), rack_specs().to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod;
  wire l, r;
  server s_choice(.uplink(l));
  server s_pin(.uplink(r));
  fiber f(.a(l), .b(r));
endmodule
module design;
  genvar i;
  generate for (i = 0; i < 1024; i = i + 1) begin : r
    rack_mod rack();
  end endgenerate
endmodule
"#,
        )
        .unwrap();
        let tcl = if use_set {
            "current_block rack_mod {\n\
               create_network_domain link\n\
               set_property RT_REACHABILITY_TERMINALS [concat [get_pins s_choice/uplink] [get_pins s_pin/uplink]] [get_domains link]\n\
               set_property RT_RACK_U 1 [get_cells s_pin]\n\
             }\n\
             set_property RT_ALLOWED_RACK_U {1 5} [get_cells -glob {r*/rack/s_choice}]\n\
             set_property RT_PREFERRED_RACK_U {1 5} [get_cells -glob {r*/rack/s_choice}]\n"
        } else {
            "current_block rack_mod {\n\
               create_network_domain link\n\
               set_property RT_REACHABILITY_TERMINALS [concat [get_pins s_choice/uplink] [get_pins s_pin/uplink]] [get_domains link]\n\
               set_property RT_RACK_U 1 [get_cells s_pin]\n\
               set_property RT_ALLOWED_RACK_U {1 5} [get_cells s_choice]\n\
               set_property RT_PREFERRED_RACK_U {1 5} [get_cells s_choice]\n\
             }\n"
        };
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U"]
            })
            .to_string(),
        )
        .unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replayed = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replayed.model_id, &replayed.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let selected_placements = saved.producer["resolution"]["selected_placements"]
            .as_array()
            .unwrap();
        assert_eq!(selected_placements.len(), 1);
        assert_eq!(selected_placements[0]["start_u"], 5);
        let rack_term = saved
            .model
            .terms
            .iter()
            .find_map(|(&k, t)| (t.label == "rack_mod").then_some(k))
            .expect("rack_mod term");
        assert_eq!(saved.model.placement_counts[&rack_term], 1024);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }

    // 1c: Mixed root pin (`r[0]/rack/s_choice` pinned to 3, `r[1..1023]` folded {3 7}).
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), rack_specs().to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod;
  wire l, r;
  server s_choice(.uplink(l));
  server s_pin(.uplink(r));
  fiber f(.a(l), .b(r));
endmodule
module design;
  genvar i;
  generate for (i = 0; i < 1024; i = i + 1) begin : r
    rack_mod rack();
  end endgenerate
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block rack_mod {\n\
               create_network_domain link\n\
               set_property RT_REACHABILITY_TERMINALS [concat [get_pins s_choice/uplink] [get_pins s_pin/uplink]] [get_domains link]\n\
             }\n\
             set_property RT_ALLOWED_RACK_U {3 7} [get_cells -glob {r*/rack/s_choice}]\n\
             set_property RT_PREFERRED_RACK_U {7 3} [get_cells -glob {r*/rack/s_choice}]\n\
             set_property RT_RACK_U 3 [get_cells {r[0]/rack/s_choice}]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U"]
            })
            .to_string(),
        )
        .unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replayed = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replayed.model_id, &replayed.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let rack_term = saved
            .model
            .terms
            .iter()
            .find_map(|(&k, t)| (t.label == "rack_mod").then_some(k))
            .expect("rack_mod term");
        let mut weights: Vec<u128> = saved.model.contexts.terms[rack_term.0 as usize]
            .iter()
            .map(|c| c.weight)
            .collect();
        weights.sort_unstable();
        assert_eq!(weights, vec![1, 1023]);
        let selected: std::collections::BTreeMap<String, u64> = saved.producer["resolution"]
            ["selected_placements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["target"].as_str().unwrap().to_owned(),
                    p["start_u"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(selected["r[0]/rack/s_choice"], 3);
        assert_eq!(selected["r[1]/rack/s_choice"], 7);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }

    // 2. N = 1024 folded Routes (both ClauseTarget::Name in repeated pairs AND ClauseTarget::Set at root)
    //    with ordinal > 0 (`b0x b0y b0z` = 8 m exceeds 5 m fiber length -> `a0x a0y` = 4 m wins at ordinal 1)
    //    and physical archive + route_preference_assessments parity.
    for use_set in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            specifications().to_string(),
        )
        .unwrap();
        let (design_v, tcl) = if use_set {
            (
                r#"(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module fiber(inout wire a, b); endmodule
module lane;
  wire l, r;
  server left0(.uplink(l)), right0(.uplink(r));
  fiber link0(.a(l), .b(r));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  genvar i;
  generate for (i = 0; i < 1024; i = i + 1) begin : lanes
    lane item();
  end endgenerate
endmodule
module design; site site(); endmodule
"#,
                "current_block lane {\n\
                   create_network_domain link\n\
                   set_property RT_REACHABILITY_TERMINALS [concat [get_pins left0/uplink] [get_pins right0/uplink]] [get_domains link]\n\
                   set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins left0/uplink]\n\
                   set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins right0/uplink]\n\
                   set_property RT_ROUTE_POLICY fixed [get_cells link0]\n\
                   set_property RT_REQUIRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells -glob {link*}]\n\
                   set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells -glob {link*}]\n\
                 }\n\
                 set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins {site/lanes[500]/item/left0/uplink}]\n",
            )
        } else {
            (
                r#"(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module fiber(inout wire a, b); endmodule
module lane;
  wire l, r;
  server left0(.uplink(l)), right0(.uplink(r));
  fiber link0(.a(l), .b(r));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  genvar i;
  generate for (i = 0; i < 1024; i = i + 1) begin : lanes
    lane item();
  end endgenerate
endmodule
module design; site site(); endmodule
"#,
                "current_block lane {\n\
                   create_network_domain link\n\
                   set_property RT_REACHABILITY_TERMINALS [concat [get_pins left0/uplink] [get_pins right0/uplink]] [get_domains link]\n\
                   set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins left0/uplink]\n\
                   set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins right0/uplink]\n\
                   set_property RT_ROUTE_POLICY fixed [get_cells link0]\n\
                   set_property RT_REQUIRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells link0]\n\
                   set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells link0]\n\
                 }\n",
            )
        };
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_ROUTE"]
            })
            .to_string(),
        )
        .unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            model_store::physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
                .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replayed = model_store::physical::rebuild_matching(
            &entry,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replayed.model_id, &replayed.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let expected_classes = if use_set { 5 } else { 1 };
        let selected_routes = saved.producer["resolution"]["selected_routes"]
            .as_array()
            .unwrap();
        assert_eq!(selected_routes.len(), expected_classes);
        assert!(selected_routes
            .iter()
            .all(|r| r["segments"] == json!(["a0x", "a0y"])));
        let assessments = saved.producer["resolution"]["route_preference_assessments"]
            .as_array()
            .unwrap();
        assert_eq!(assessments.len(), expected_classes);
        assert!(assessments.iter().all(|a| a["rank"] == 1));
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

fn verify_coupled_parity_returning(
    entry: &Path,
    mode: fabric_model::optical::ConstraintMode,
) -> fabric_engine::model_store::StoredModel {
    use fabric_engine::model_store;
    let before = model_store::flat_expansions_on_this_thread();
    let out = tempfile::tempdir().unwrap();
    let (actual_entry, _staged, sealed) = match model_store::physical::build_archive(
        entry,
        out.path(),
        mode,
        false,
    ) {
        Ok(sealed) => (entry.to_path_buf(), None, sealed),
        Err(err) => {
            // Synthetic multi-component unit fixtures that omit `create_network_domain`
            // fail only graph reachability checks at archive publication; copy to a temp
            // project with a single witness domain so archive publication and replay run.
            let Some(failed) = err.downcast_ref::<model_store::physical::FailedChecks>() else {
                panic!("archive build failed before checks: {err:#}");
            };
            let non_graph: Vec<_> = failed
                .checks
                .report
                .checks()
                .iter()
                .filter(|c| {
                    !c.passed
                        && c.severity == fabric_validate::CheckSeverity::Error
                        && !matches!(
                            c.check_name(),
                            "graph.full_mesh_reachability"
                                | "graph.fabric_only_reachability"
                                | "graph.no_partitions"
                        )
                })
                .collect();
            assert!(
                non_graph.is_empty(),
                "unexpected design validation failure: {non_graph:?}"
            );
            let staged = tempfile::tempdir().unwrap();
            let src_dir = entry.parent().unwrap();
            for item in fs::read_dir(src_dir).unwrap() {
                let item = item.unwrap();
                fs::copy(item.path(), staged.path().join(item.file_name())).unwrap();
            }
            let staged_entry = staged.path().join(entry.file_name().unwrap());
            let proj = fabric_verilog::project::Project::load(&staged_entry).unwrap();
            let (reg, _) = fabric_engine::verilog::read_specifications(&proj).unwrap();
            let flat_design = fabric_verilog::elaborate::Elaborator::default()
                .elaborate(&proj, &Default::default())
                .unwrap();
            // Collect exact computer NIC pins and group connected endpoints by shared nets/switches/cables.
            let inst_by_path: std::collections::BTreeMap<
                String,
                &fabric_verilog::elaborate::Instance,
            > = flat_design
                .instances
                .iter()
                .map(|i| (i.path.canonical(), i))
                .collect();
            let mut uf_parent: Vec<usize> = (0..flat_design.instances.len()).collect();
            fn uf_find(p: &mut [usize], mut x: usize) -> usize {
                while p[x] != x {
                    p[x] = p[p[x]];
                    x = p[x];
                }
                x
            }
            let mut bit_owner: std::collections::BTreeMap<
                (String, fabric_verilog::elaborate::Bit),
                usize,
            > = std::collections::BTreeMap::new();
            let link_bit = |uf_parent: &mut [usize],
                            bit_owner: &mut std::collections::BTreeMap<
                (String, fabric_verilog::elaborate::Bit),
                usize,
            >,
                            scope: String,
                            bit: fabric_verilog::elaborate::Bit,
                            owner: usize| {
                let key = (scope, bit);
                if let Some(&prev) = bit_owner.get(&key) {
                    let ra = uf_find(uf_parent, prev);
                    let rb = uf_find(uf_parent, owner);
                    if ra != rb {
                        uf_parent[ra] = rb;
                    }
                } else {
                    bit_owner.insert(key, owner);
                }
            };
            for (idx, inst) in flat_design.instances.iter().enumerate() {
                let parent_path = inst.parent.canonical();
                let parent_mod_name = if parent_path.is_empty() {
                    flat_design.top.as_str()
                } else {
                    inst_by_path[&parent_path].module_type.as_str()
                };
                let Some(cell) = flat_design
                    .modules
                    .get(parent_mod_name)
                    .and_then(|m| m.cells.get(&inst.local_name))
                else {
                    continue;
                };
                let conducts = inst
                    .specification
                    .as_ref()
                    .and_then(|id| reg.components.get(id))
                    .is_some_and(|spec| {
                        use fabric_verilog::specification::ComponentKind;
                        matches!(
                            spec.kind,
                            ComponentKind::Computer
                                | ComponentKind::Switch
                                | ComponentKind::Cable
                                | ComponentKind::LinkRequest
                                | ComponentKind::Panel
                                | ComponentKind::InternalLink
                                | ComponentKind::Component
                        )
                    });
                if conducts {
                    for bits in cell.connections.values() {
                        for bit in bits.iter() {
                            link_bit(
                                &mut uf_parent,
                                &mut bit_owner,
                                parent_path.clone(),
                                bit,
                                idx,
                            );
                        }
                    }
                }
                // Also equate parent-module wires with child-module port wires across hierarchy.
                if let Some(child_mod) = flat_design.modules.get(&inst.module_type) {
                    let child_path = inst.path.canonical();
                    for (port_name, port_def) in &child_mod.ports {
                        if let Some(conn_bits) = cell.connections.get(port_name) {
                            for (p_bit, c_bit) in conn_bits.iter().zip(port_def.bits.iter()) {
                                let port_node = uf_parent.len();
                                uf_parent.push(port_node);
                                link_bit(
                                    &mut uf_parent,
                                    &mut bit_owner,
                                    parent_path.clone(),
                                    p_bit,
                                    port_node,
                                );
                                link_bit(
                                    &mut uf_parent,
                                    &mut bit_owner,
                                    child_path.clone(),
                                    c_bit,
                                    port_node,
                                );
                            }
                        }
                    }
                }
            }
            // Also union child NIC controllers with their enclosing computer instance by path prefix.
            let comp_indices: Vec<(String, usize)> = flat_design
                .instances
                .iter()
                .enumerate()
                .filter(|(_, i)| {
                    i.specification
                        .as_ref()
                        .and_then(|s| reg.components.get(s))
                        .is_some_and(|c| {
                            c.kind == fabric_verilog::specification::ComponentKind::Computer
                        })
                })
                .map(|(idx, i)| (i.path.canonical(), idx))
                .collect();
            for (idx, inst) in flat_design.instances.iter().enumerate() {
                let p = inst.path.canonical();
                for (comp_path, comp_idx) in &comp_indices {
                    if p.starts_with(&format!("{comp_path}/")) {
                        let ra = uf_find(&mut uf_parent, idx);
                        let rb = uf_find(&mut uf_parent, *comp_idx);
                        if ra != rb {
                            uf_parent[ra] = rb;
                        }
                    }
                }
            }
            let mut groups: std::collections::BTreeMap<usize, Vec<String>> =
                std::collections::BTreeMap::new();
            for (comp_path, comp_idx) in &comp_indices {
                let inst = inst_by_path[comp_path];
                let spec = &reg.components[inst.specification.as_ref().unwrap()];
                let module = &flat_design.modules[&inst.module_type];
                let root = uf_find(&mut uf_parent, *comp_idx);
                let entry_pins = groups.entry(root).or_default();
                for iface_name in spec.interfaces.keys() {
                    let Some(port) = module.ports.get(iface_name) else {
                        continue;
                    };
                    if port.bits.len() <= 1 {
                        entry_pins.push(format!("{comp_path}/{iface_name}"));
                    } else {
                        let step: i64 = if port.upto != 0 { -1 } else { 1 };
                        let first: i64 = if port.upto != 0 {
                            port.offset + (port.bits.len() as i64) - 1
                        } else {
                            port.offset
                        };
                        for k in 0..port.bits.len() {
                            let bit_idx = first + step * (k as i64);
                            entry_pins.push(format!("{comp_path}/{iface_name}[{bit_idx}]"));
                        }
                    }
                }
            }
            let tcl_path = staged.path().join("constraints.tcl");
            let mut tcl = fs::read_to_string(&tcl_path).unwrap_or_default();
            for (g_idx, (_, pins)) in groups.into_iter().enumerate() {
                if pins.is_empty() {
                    continue;
                }
                tcl.push_str(&format!("\nset _uw_pins_{g_idx} [list]\n"));
                for p in pins {
                    if p.ends_with(']') {
                        tcl.push_str(&format!(
                            "set _uw_pins_{g_idx} [concat $_uw_pins_{g_idx} [get_pins {{{p}}}]]\n"
                        ));
                    } else {
                        let escaped: String = p
                            .chars()
                            .flat_map(|c| {
                                if matches!(
                                    c,
                                    '[' | ']'
                                        | '.'
                                        | '+'
                                        | '*'
                                        | '?'
                                        | '('
                                        | ')'
                                        | '^'
                                        | '$'
                                        | '\\'
                                        | '|'
                                        | '{'
                                        | '}'
                                ) {
                                    vec!['\\', c]
                                } else {
                                    vec![c]
                                }
                            })
                            .collect();
                        tcl.push_str(&format!(
                                "set _uw_pins_{g_idx} [concat $_uw_pins_{g_idx} [list [lindex [get_pins -regexp {{^{escaped}(\\[0\\])?$}}] 0]]]\n"
                            ));
                    }
                }
                tcl.push_str(&format!(
                    "set _uw_d_{g_idx} [create_network_domain _uw_{g_idx}]\n\
                     set_property RT_REACHABILITY_TERMINALS $_uw_pins_{g_idx} $_uw_d_{g_idx}\n"
                ));
            }
            fs::write(&tcl_path, tcl).unwrap();
            let retry_out = tempfile::tempdir().unwrap();
            let sealed =
                model_store::physical::build_archive(&staged_entry, retry_out.path(), mode, false)
                    .unwrap();
            fs::copy(
                retry_out.path().join("model.sqlite"),
                out.path().join("model.sqlite"),
            )
            .unwrap();
            fs::copy(
                retry_out.path().join(model_store::SEAL_FILE),
                out.path().join(model_store::SEAL_FILE),
            )
            .unwrap();
            (staged_entry, Some(staged), sealed)
        }
    };
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = model_store::physical::rebuild_matching(
        &actual_entry,
        replay_dir.path(),
        mode,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replayed.model_id, &replayed.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert!(saved.producer.contains_key("resolution"));
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    saved
}

fn verify_selected_parity_and_store(
    entry: &Path,
    mode: fabric_model::optical::ConstraintMode,
) -> fabric_engine::model_store::StoredModel {
    verify_coupled_parity_returning(entry, mode)
}

#[test]
fn r3_defect_1_probe_11_stock_rack_uncoupled_route_and_tamper() {
    use fabric_model::optical::ConstraintMode;

    let make_specs = || {
        let mut specs = specifications();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let comps = specs["components"].as_array_mut().unwrap();
        comps.push(json!({
            "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
            "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}
        }));
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" {
                c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
            }
        }
        let mut sw = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        sw["id"] = json!("example.sw-iso.v1");
        sw["kind"] = json!("switch");
        sw["switch_tier"] = json!("leaf");
        sw["interfaces"] = json!({
            "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
            "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}},
            "p_b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pb0"]}},
            "p_b_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pb_out"]}}
        });
        sw["terminals"] = json!([
            {"id":"pa0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa_out","logical_index":2,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pb0","logical_index":3,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pb_out","logical_index":4,"modes":["eth100"],"connector":"LcDuplex"}
        ]);
        comps.push(sw);

        let mut fiber = comps.iter().find(|c| c["id"] == STOCK_B).unwrap().clone();
        fiber["id"] = json!("example.fiber9.v1");
        comps.push(fiber);
        specs
    };

    let design_v = r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out, p_b, p_b_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.fiber9.v1" *) module fiber9(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, sa, sa_out, ra, lb, sb, sb_out, rb);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
  server left_b(.uplink(lb));
  server right_b(.uplink(rb));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out), .p_b(sb), .p_b_out(sb_out));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra, lb, sb, sb_out, rb;
  rack_mod r0(.la(la), .sa(sa), .sa_out(sa_out), .ra(ra), .lb(lb), .sb(sb), .sb_out(sb_out), .rb(rb));
  cable_a c_la(.a(la), .b(sa));
  link_req c_ra(.a(sa_out), .b(ra));
  fiber9 c_lb(.a(lb), .b(sb));
  cable_a c_rb(.a(sb_out), .b(rb));
endmodule
module design; site site(); endmodule
"#;

    // 1. Challenger R2 probe_11: RT_CONTRACT_SEVERITY warning + RT_PHYSICAL_PORT + Rack + Stock + uncoupled Route
    //    (both with and without RT_PREFERRED_ROUTE, in Strict and Warn modes).
    for (with_preferred_route, mode) in [
        (true, ConstraintMode::Strict),
        (true, ConstraintMode::Warn),
        (false, ConstraintMode::Strict),
        (false, ConstraintMode::Warn),
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), make_specs().to_string()).unwrap();
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        let mut tcl = format!(
            "create_network_domain plane0\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/r0/left_a/uplink] [get_pins site/r0/right_a/uplink]] [get_domains plane0]\n\
             create_network_domain plane1\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/r0/left_b/uplink] [get_pins site/r0/right_b/uplink]] [get_domains plane1]\n\
             set_property RT_PLANE_FROM_DOMAIN [get_domains plane0] [create_plane plane0]\n\
             set_property RT_PLANE_FROM_DOMAIN [get_domains plane1] [create_plane plane1]\n\
             set c [create_contract independent_planes]\n\
             set_property RT_CONTRACT_PLANES [get_planes -glob {{plane*}}] $c\n\
             set_property RT_CONTRACT_DISJOINT {{switch}} $c\n\
             set_property RT_CONTRACT_SEVERITY warning $c\n\
             set_property RT_PHYSICAL_PORT pa1 [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
             set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/r0/left_a]\n\
             set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
             set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/c_ra]\n\
             set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/left_b/uplink]\n\
             set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/sw_a/p_b]\n\
             set_property RT_ROUTE_POLICY fixed [get_cells site/c_lb]\n\
             set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_lb]\n"
        );
        let mut objectives = vec!["RT_PREFERRED_RACK_U", "RT_PREFERRED_CABLE_STOCK"];
        if with_preferred_route {
            tcl.push_str(
                "set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells site/c_lb]\n",
            );
            objectives.insert(1, "RT_PREFERRED_ROUTE");
        }
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": objectives
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, mode);
    }

    // 2. Early placement=0 overlap rejection (`record_exact_rack_rejection` -> routes=[], feasible=false)
    //    alongside Stock + uncoupled Route.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), make_specs().to_string()).unwrap();
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PHYSICAL_PORT pa1 [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 1 [get_cells site/r0/right_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/c_ra]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/left_b/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/sw_a/p_b]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_lb]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_lb]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_lb]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_selected_parity_and_store(&entry, ConstraintMode::Strict);
        assert_eq!(
            stored.producer["resolution"]["candidates"][0]["feasible"],
            false
        );
        assert!(stored.producer["resolution"]["candidates"][0]["routes"].is_null());
        assert_eq!(
            stored.producer["resolution"]["candidates"][2]["feasible"],
            true
        );
    }
}

#[test]
fn r3_defect_1_stock_port_rack_route_and_port_unranked_stock() {
    use fabric_model::optical::ConstraintMode;

    let mut specs = specifications();
    let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
    let comps = specs["components"].as_array_mut().unwrap();
    comps.push(json!({
        "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
        "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}
    }));
    for c in comps.iter_mut() {
        if c["id"] == "example.server.v1" {
            c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
        }
    }
    let mut sw = comps
        .iter()
        .find(|c| c["id"] == "example.server.v1")
        .unwrap()
        .clone();
    sw["id"] = json!("example.sw-port-reject.v1");
    sw["kind"] = json!("switch");
    sw["switch_tier"] = json!("leaf");
    sw["interfaces"] = json!({
        "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}}
    });
    // pa0 uses a mismatched connector/mode so port=0 rejects in ranked_wiring!
    sw["terminals"] = json!([
        {"id":"pa0","logical_index":0,"modes":["infiniband400"],"connector":"Osfp"},
        {"id":"pa1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"}
    ]);
    sw["modes"] = json!([
        {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
        {"id":"infiniband400","protocol":"infiniband","rate_bps":{"literal":400000000000u64},"lanes":{"literal":4}}
    ]);
    comps.push(sw);

    let mut fiber = comps.iter().find(|c| c["id"] == STOCK_B).unwrap().clone();
    fiber["id"] = json!("example.fiber9.v1");
    comps.push(fiber);

    // 1. Stock + Port + Rack + Route (port=0 rejects early in ranked_wiring, port=1 succeeds across all Rack/Route/Stock).
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-port-reject.v1" *) module sw_port(inout wire p_a); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.fiber9.v1" *) module fiber9(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, sa, ra, rb);
  server left(.uplink(la));
  sw_port sw(.p_a(sa));
  server right(.uplink(ra));
  server right_b(.uplink(rb));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, ra, rb;
  rack_mod r0(.la(la), .sa(la), .ra(ra), .rb(rb));
  link_req c_ra(.a(la), .b(ra));
  fiber9 c_lb(.a(ra), .b(rb));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        // Keep clean distinct wires in rack_mod so c_ra connects sw/p_a -> right/uplink and c_lb connects left/uplink -> right_b/uplink.
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-port-reject.v1" *) module sw_port(inout wire p_a); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.fiber9.v1" *) module fiber9(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, sa, ra, rb);
  server left(.uplink(la));
  sw_port sw(.p_a(sa));
  server right(.uplink(ra));
  server right_b(.uplink(rb));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, ra, rb;
  rack_mod r0(.la(la), .sa(sa), .ra(ra), .rb(rb));
  link_req c_ra(.a(sa), .b(ra));
  fiber9 c_lb(.a(la), .b(rb));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/r0/left]\n\
                 set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/r0/left]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/c_ra]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/left/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_b/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_lb]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_lb]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_lb]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": [
                    "RT_PREFERRED_PORT",
                    "RT_PREFERRED_RACK_U",
                    "RT_PREFERRED_ROUTE",
                    "RT_PREFERRED_CABLE_STOCK"
                ]
            })
            .to_string(),
        )
        .unwrap();
        for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
            let stored = verify_selected_parity_and_store(&entry, mode);
            if mode == ConstraintMode::Strict {
                // Candidate 0 is rejected at port=0; candidate 1 is feasible at port=1.
                assert_eq!(
                    stored.producer["resolution"]["candidates"][0]["feasible"],
                    false
                );
                assert_eq!(
                    stored.producer["resolution"]["candidates"][1]["feasible"],
                    true
                );
            }
        }
    }

    // 2. Port + unranked multi-alternative AllowedCableStock (`stock=0` fails route length 5m < 8m, `stock=1` 9m wins).
    {
        let mut specs_unranked = specs.clone();
        let sw_u = specs_unranked["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "example.sw-port-reject.v1")
            .unwrap();
        sw_u["interfaces"] = json!({
            "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
            "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}}
        });
        sw_u["terminals"] = json!([
            {"id":"pa0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa_out","logical_index":2,"modes":["eth100"],"connector":"LcDuplex"}
        ]);

        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs_unranked.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-port-reject.v1" *) module sw_port(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra;
  server left(.uplink(la));
  sw_port sw(.p_a(sa), .p_a_out(sa_out));
  server right(.uplink(ra));
  cable_a c_la(.a(la), .b(sa));
  link_req c_ra(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_PORT {{pa1 pa0}} [get_pins site/sw/p_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/sw/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/right/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert_eq!(
            stored.producer["resolution"]["candidates"][0]["feasible"],
            false
        );
        assert_eq!(
            stored.producer["resolution"]["candidates"][1]["feasible"],
            true
        );
    }
}

#[test]
fn r3_defect_2_probe_5b_enclosing_mode_rack_stock_strict_and_warn() {
    use fabric_model::optical::ConstraintMode;

    let make_specs = |warn_optical: bool| {
        let mut specs = specifications();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let comps = specs["components"].as_array_mut().unwrap();
        comps.push(json!({
            "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
            "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}
        }));
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" {
                let max_loss = if warn_optical { 3000 } else { 10000 };
                c["source"]["title"] = json!("Configured fixture server");
                c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
                c["terminals"][0]["modes"] = json!(["eth100", "eth200"]);
                c["modes"] = json!([
                    {
                        "id":"eth100","protocol":"ethernet",
                        "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                        "max_channel_insertion_loss":{"value":{"literal":max_loss},"unit":"millidecibels"}
                    },
                    {
                        "id":"eth200","protocol":"ethernet",
                        "rate_bps":{"literal":200000000000u64},"lanes":{"literal":1},
                        "max_channel_insertion_loss":{"value":{"literal":max_loss},"unit":"millidecibels"}
                    }
                ]);
            }
            if c["id"] == STOCK_A || c["id"] == STOCK_B {
                c["source"]["title"] = json!("Configured fixture cable");
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(|t| {
                        t["modes"] = json!(["eth100", "eth200"]);
                    });
                c["cable"]["attenuation"] = json!({
                    "value": {"literal": 500000},
                    "unit": "millidecibels_per_kilometer"
                });
                c["modes"] = json!([
                    {
                        "id":"eth100","protocol":"ethernet",
                        "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}
                    },
                    {
                        "id":"eth200","protocol":"ethernet",
                        "rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}
                    }
                ]);
            }
        }
        specs
    };

    let subcase_a_hdl = r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod;
  wire l, r;
  server left0(.uplink(l));
  server right0(.uplink(r));
  link_req link0(.a(l), .b(r));
endmodule
module pair;
  wire l, r;
  server left0(.uplink(l));
  server right0(.uplink(r));
  link_req link0(.a(l), .b(r));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  rack_mod rm();
  pair p0();
  pair p1();
endmodule
module design; site site(); endmodule
"#;

    let pair_hdl = r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire l, r);
  server left0(.uplink(l));
  server right0(.uplink(r));
endmodule
module pair;
  wire l, r;
  rack_mod rm(.l(l), .r(r));
  link_req link0(.a(l), .b(r));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  pair p0();
  pair p1();
endmodule
module design; site site(); endmodule
"#;

    // 1. Subcase A: probe_5b with RT_PREFERRED_MODE in enclosing `current_block pair`,
    //    Rack + Stock in root, across Strict and Warn (including optical-warning tie-breaking!).
    for (warn_optical, mode) in [
        (false, ConstraintMode::Strict),
        (false, ConstraintMode::Warn),
        (true, ConstraintMode::Warn),
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(warn_optical).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), subcase_a_hdl).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "current_block pair {{\n\
                   set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets l]\n\
                 }}\n\
                 set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/rm/left0]\n\
                 set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/rm/left0]\n\
                 set_property RT_RACK_U 5 [get_cells site/rm/right0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/rm/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/p0/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/p0/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/p1/link0]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, mode);
    }

    // 2. Subcase B: RT_ALLOWED_RACK_U / RT_PREFERRED_RACK_U inside `current_block rack_mod`
    //    AND p0/p1 selecting different stocks and different cable modes (both Strict & Warn).
    {
        let mut specs = make_specs(false);
        for c in specs["components"].as_array_mut().unwrap().iter_mut() {
            if c["id"] == STOCK_A {
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(|t| {
                        t["modes"] = json!(["eth100"]);
                    });
                c["cable"]["attenuation"] = json!({
                    "value": {"literal": 500000},
                    "unit": "millidecibels_per_kilometer"
                });
                c["modes"] = json!([{
                    "id":"eth100","protocol":"ethernet",
                    "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}
                }]);
            }
        }
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(dir.path().join("design.v"), pair_hdl).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "current_block rack_mod {{\n\
                   set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells left0]\n\
                   set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells left0]\n\
                   set_property RT_RACK_U 5 [get_cells right0]\n\
                 }}\n\
                 current_block pair {{\n\
                   set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets l]\n\
                 }}\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/p0/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/p0/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/p1/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/p1/link0]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
            verify_coupled_parity_returning(&entry, mode);
        }
    }

    // 3. Subcase B2: p0 and p1 share `pair` without stock-splitting (same stock `STOCK_A`)
    //    but select different cable modes (`passive_mode_scopes` non-empty alongside `rack_mod`).
    {
        let specs = make_specs(false);
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(dir.path().join("design.v"), pair_hdl).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "current_block rack_mod {{\n\
                   set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells left0]\n\
                   set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells left0]\n\
                   set_property RT_RACK_U 5 [get_cells right0]\n\
                 }}\n\
                 current_block pair {{\n\
                   set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets l]\n\
                 }}\n\
                 set_property RT_REQUIRE_MODE eth100 [get_nets site/p1/l]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/p0/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/p0/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/p1/link0]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
            verify_coupled_parity_returning(&entry, mode);
        }
    }

    // 4. Subcase C: 2-objective Mode + Stock with enclosing `current_block pair` under Strict and Warn
    //    plus tamper checks on constraint_warnings, objective_ranks, preference_assessments.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(true).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), pair_hdl).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "current_block pair {{\n\
                   set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets l]\n\
                 }}\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/p0/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/p0/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/p1/link0]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        let stored_warn = verify_coupled_parity_returning(&entry, ConstraintMode::Warn);
        assert!(
            stored_warn.producer["resolution"]["candidates"][0]["constraint_warnings"].is_null()
        );
        assert!(
            stored_warn.producer["resolution"]["candidates"][1]["constraint_warnings"]
                .as_u64()
                .unwrap()
                > 0
        );
    }
}

#[test]
fn r3_defect_1_rack_route_single_route_ordinal_gt_0_and_tamper() {
    use fabric_model::optical::ConstraintMode;

    let mut specs = specifications();
    let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
    let comps = specs["components"].as_array_mut().unwrap();
    comps.push(json!({
        "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
        "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}
    }));
    for c in comps.iter_mut() {
        if c["id"] == "example.server.v1" {
            c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
        }
    }
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        dir.path().join("design.v"),
        r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire l, r);
  server left0(.uplink(l));
  server right0(.uplink(r));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire l, r;
  rack_mod rm(.l(l), .r(r));
  fiber c0(.a(l), .b(r));
endmodule
module design; site site(); endmodule
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        "set_property RT_ALLOWED_RACK_U {1 3} [get_cells site/rm/left0]\n\
         set_property RT_PREFERRED_RACK_U {3 1} [get_cells site/rm/left0]\n\
         set_property RT_RACK_U 5 [get_cells site/rm/right0]\n\
         set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/rm/left0/uplink]\n\
         set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/rm/right0/uplink]\n\
         set_property RT_ROUTE_POLICY fixed [get_cells site/c0]\n\
         set_property RT_REQUIRED_ROUTE {{a0x a0y}} [get_cells site/c0]\n\
         set_property RT_PREFERRED_ROUTE {{a0x a0y}} [get_cells site/c0]\n",
    )
    .unwrap();
    let entry = dir.path().join("design.json");
    fs::write(
        &entry,
        json!({
            "format":"computwin.design.v1","top":"design","sources":["design.v"],
            "specifications":["devices.json"],"constraints":["constraints.tcl"],
            "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE"]
        })
        .to_string(),
    )
    .unwrap();
    verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
}

#[test]
fn r4_defect_2_and_5_port_early_rejection_unranked_stock_and_unconstrained_pool() {
    use fabric_model::optical::ConstraintMode;

    let make_specs = |pa0_mismatch: bool, mode_stock_test: bool| {
        let mut specs = specifications();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let comps = specs["components"].as_array_mut().unwrap();
        comps.push(json!({
            "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
            "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}
        }));
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" {
                c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
                if mode_stock_test {
                    c["terminals"][0]["modes"] = json!(["eth100", "eth200"]);
                    c["modes"] = json!([
                        {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                        {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                    ]);
                }
            }
            if mode_stock_test && (c["id"] == STOCK_A || c["id"] == STOCK_B) {
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(|t| {
                        t["modes"] = json!(["eth100", "eth200"]);
                    });
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
            }
        }
        let mut sw = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        sw["id"] = json!("example.sw-port.v1");
        sw["kind"] = json!("switch");
        sw["switch_tier"] = json!("leaf");
        sw["interfaces"] = json!({
            "p_a": {"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
            "p_a_out": {"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}}
        });
        let pa0_modes = if pa0_mismatch {
            json!(["eth200"])
        } else {
            json!(["eth100"])
        };
        let out_modes = if mode_stock_test {
            json!(["eth100", "eth200"])
        } else {
            json!(["eth100"])
        };
        sw["terminals"] = json!([
            {"id":"pa0","logical_index":0,"modes":pa0_modes,"connector":"LcDuplex"},
            {"id":"pa1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa_out","logical_index":2,"modes":out_modes,"connector":"LcDuplex"}
        ]);
        if !mode_stock_test {
            sw["modes"] = json!([
                {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
            ]);
        }
        comps.push(sw);
        specs
    };

    let design_v = r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-port.v1" *) module sw_port(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, sa, sa_out, ra);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
  sw_port sw_a(.p_a(sa), .p_a_out(sa_out));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra;
  rack_mod r0(.la(la), .sa(sa), .sa_out(sa_out), .ra(ra));
  cable_a c_la(.a(la), .b(sa));
  link_req c_ra(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#;

    // 1. Defect 2 Case A: Port (ranked) + unranked AllowedCableStock + RequiredRoute with pa0 mismatch.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(true, false).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{b0x b0y b0z}}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_selected_parity_and_store(&entry, ConstraintMode::Strict);
        assert_eq!(
            stored.producer["resolution"]["candidates"][0]["feasible"],
            false
        );
        assert!(stored.producer["resolution"]["candidates"][0]["routes"].is_null());
        assert_eq!(
            stored.producer["resolution"]["selected_ports"][0]["terminal"],
            "pa1"
        );
    }

    // 2. Defect 2 Case B: 4-obj Port + Rack + Route + Stock with pa0 mismatch + tamper routes=[] on passing port.
    for pa0_mismatch in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(pa0_mismatch, false).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        if pa0_mismatch {
            verify_selected_parity_and_store(&entry, ConstraintMode::Strict);
        } else {
            verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        }
    }

    // 3. Defect 2 Sibling: Port + Mode + Stock (3-obj) with pa0 mismatch.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(true, true).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa_out]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
    }

    // 3b. Defect 2 Sibling: Port + Mode + Route + Stock (4-obj) with pa0 mismatch.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(true, true).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa_out]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/c_ra]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
    }

    // 3c. Defect 2 Caveat 3: Port + Mode + RequiredRoute (2-obj) without false verify_saved failure.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(true, true).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            design_v.replace("link_req c_ra", "cable_a c_ra"),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_PREFERRED_MODE {eth200 eth100} [get_nets site/sa]\n\
             set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/r0/sw_a/p_a_out]\n\
             set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/r0/right_a/uplink]\n\
             set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
             set_property RT_REQUIRED_ROUTE {{a0x a0y}} [get_cells site/c_ra]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        verify_selected_parity_and_store(&entry, ConstraintMode::Strict);
    }

    // 4. Defect 5a: Unranked Port (unconstrained pool) + AllowedCableStock + RequiredRoute (objectives = []).
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(true, false).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{b0x b0y b0z}}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": []
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_selected_parity_and_store(&entry, ConstraintMode::Strict);
        assert_eq!(
            stored.producer["resolution"]["selected_ports"][0]["terminal"],
            "pa1"
        );
    }

    // 5. Defect 5b: Unconstrained pool + Rack + Route + Stock objectives (`fin_6_unconstrained_pool_with_objectives`).
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(false, false).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/c_ra]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert_eq!(
            stored.producer["resolution"]["candidates"]
                .as_array()
                .unwrap()
                .len(),
            16
        );
        assert_eq!(
            stored.producer["resolution"]["selected_ports"][0]["terminal"],
            "pa0"
        );
    }
}

#[test]
fn r4_defect_3_and_4_mode_route_stock_and_colocated_mode_rules() {
    use fabric_model::optical::ConstraintMode;

    let make_specs = || {
        let mut specs = specifications();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let comps = specs["components"].as_array_mut().unwrap();
        comps.push(json!({
            "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
            "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}
        }));
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" {
                c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
                c["terminals"][0]["modes"] = json!(["eth100", "eth200"]);
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
            }
            if c["id"] == STOCK_A || c["id"] == STOCK_B {
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(|t| {
                        t["modes"] = json!(["eth100", "eth200"]);
                    });
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
            }
        }
        specs
    };

    let pair_hdl = r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire l, r);
  server left0(.uplink(l));
  server right0(.uplink(r));
endmodule
module pair;
  wire l, r;
  server left0(.uplink(l));
  server right0(.uplink(r));
  link_req link0(.a(l), .b(r));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire rl, rr;
  rack_mod rm(.l(rl), .r(rr));
  link_req rlink(.a(rl), .b(rr));
  pair p0();
  pair p1();
endmodule
module design; site site(); endmodule
"#;

    // 1. Defect 3: 3-obj Mode + Route + Stock (Strict & Warn), plus tamper checks on routes.
    for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), make_specs().to_string()).unwrap();
        fs::write(dir.path().join("design.v"), pair_hdl).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "current_block pair {{\n\
                   set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets l]\n\
                 }}\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/p0/left0/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/p0/right0/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/p0/link0]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/p0/link0]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/p0/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/p0/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/p0/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/p1/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/rlink]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, mode);
    }

    // 2. Defect 3: 4-obj Mode + Rack + Route + Stock (Strict & Warn).
    for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), make_specs().to_string()).unwrap();
        fs::write(dir.path().join("design.v"), pair_hdl).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "current_block pair {{\n\
                   set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets l]\n\
                 }}\n\
                 set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/rm/left0]\n\
                 set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/rm/left0]\n\
                 set_property RT_RACK_U 5 [get_cells site/rm/right0]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/p0/left0/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/p0/right0/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/p0/link0]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/p0/link0]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/p0/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/p0/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/p0/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/p1/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/rlink]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE", "RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, mode);
    }

    // 3. Defect 4: Co-located RT_PREFERRED_MODE + RT_REQUIRE_MODE in current_block pair (Strict & Warn).
    for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), make_specs().to_string()).unwrap();
        fs::write(dir.path().join("design.v"), pair_hdl).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "current_block pair {{\n\
                   set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets l]\n\
                   set_property RT_REQUIRE_MODE eth100 [get_nets l]\n\
                 }}\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/p0/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/p0/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/p1/link0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/rlink]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, mode);
    }

    // 4. Defect 4 Conflict: root RT_REQUIRE_MODE eth200 vs current_block pair RT_REQUIRE_MODE eth100.
    {
        let single_pair_hdl = r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire l, r);
  server left0(.uplink(l));
  server right0(.uplink(r));
endmodule
module pair;
  wire l, r;
  rack_mod rm(.l(l), .r(r));
  link_req link0(.a(l), .b(r));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  pair p0();
endmodule
module design; site site(); endmodule
"#;
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), make_specs().to_string()).unwrap();
        fs::write(dir.path().join("design.v"), single_pair_hdl).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "current_block pair {{\n\
                   set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets l]\n\
                   set_property RT_REQUIRE_MODE eth100 [get_nets l]\n\
                 }}\n\
                 set_property RT_REQUIRE_MODE eth200 [get_nets site/p0/l]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/p0/link0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/p0/link0]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let out = tempfile::tempdir().unwrap();
        let term_err = physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
            .err()
            .unwrap();
        assert!(
            !fabric_engine::build::uncomposed::is_uncomposed(&term_err),
            "{term_err:#}"
        );
        assert!(
            matches!(
                term_err.downcast_ref::<ResolutionFailure>(),
                Some(ResolutionFailure::Infeasible(_))
            ) || format!("{term_err:#}").contains("RT_REQUIRE_MODE"),
            "{term_err:#}"
        );
    }
}

#[test]
fn r4_defect_6_tamper_hardening_and_prefroute_false() {
    use fabric_model::optical::ConstraintMode;

    let make_specs = || {
        let mut specs = specifications();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let comps = specs["components"].as_array_mut().unwrap();
        comps.push(json!({
            "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
            "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}
        }));
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" {
                c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
            }
        }
        let mut sw = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        sw["id"] = json!("example.sw-iso.v1");
        sw["kind"] = json!("switch");
        sw["switch_tier"] = json!("leaf");
        sw["interfaces"] = json!({
            "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
            "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}},
            "p_b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pb0"]}},
            "p_b_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pb_out"]}}
        });
        sw["terminals"] = json!([
            {"id":"pa0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa_out","logical_index":2,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pb0","logical_index":3,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pb_out","logical_index":4,"modes":["eth100"],"connector":"LcDuplex"}
        ]);
        comps.push(sw);
        specs
    };

    let design_v = r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out, p_b, p_b_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, sa, sa_out, ra, lb, sb, sb_out, rb);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
  server left_b(.uplink(lb));
  server right_b(.uplink(rb));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out), .p_b(sb), .p_b_out(sb_out));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra, lb, sb, sb_out, rb;
  rack_mod r0(.la(la), .sa(sa), .sa_out(sa_out), .ra(ra), .lb(lb), .sb(sb), .sb_out(sb_out), .rb(rb));
  cable_a c_la(.a(la), .b(sa));
  link_req c_ra(.a(sa_out), .b(ra));
  cable_a c_lb(.a(lb), .b(sb));
  cable_a c_rb(.a(sb_out), .b(rb));
endmodule
module design; site site(); endmodule
"#;

    // 1. Defect 6a: probe_11 with placement=0 overlap cutoff -> dropping candidates[0] or wiping placements must fail verify.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), make_specs().to_string()).unwrap();
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PHYSICAL_PORT pa1 [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 1 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/c_ra]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/left_b/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/sw_a/p_b]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_lb]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_lb]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_lb]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_selected_parity_and_store(&entry, ConstraintMode::Strict);
        assert_eq!(
            stored.producer["resolution"]["candidates"][0]["feasible"],
            false
        );
        assert_eq!(
            stored.producer["resolution"]["candidates"][1]["feasible"],
            false
        );
    }

    // 2. Defect 6b & probe_11_prefroute_false: non-optimum isolation_findings=99, constraint_warnings=99,
    //    and prefroute=false parity + verify in Strict & Warn.
    for (pref_route, mode) in [
        (true, ConstraintMode::Warn),
        (false, ConstraintMode::Strict),
        (false, ConstraintMode::Warn),
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), make_specs().to_string()).unwrap();
        fs::write(dir.path().join("design.v"), design_v).unwrap();
        let pref_route_line = if pref_route {
            "set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells site/c_lb]\n"
        } else {
            ""
        };
        let objectives = if pref_route {
            json!([
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_RACK_U",
                "RT_PREFERRED_ROUTE",
                "RT_PREFERRED_CABLE_STOCK"
            ])
        } else {
            json!([
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_RACK_U",
                "RT_PREFERRED_CABLE_STOCK"
            ])
        };
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "create_network_domain plane0\n\
                 set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/r0/left_a/uplink] [get_pins site/r0/right_a/uplink]] [get_domains plane0]\n\
                 create_network_domain plane1\n\
                 set_property RT_REACHABILITY_TERMINALS [concat [get_pins site/r0/left_b/uplink] [get_pins site/r0/right_b/uplink]] [get_domains plane1]\n\
                 set_property RT_PLANE_FROM_DOMAIN [get_domains plane0] [create_plane plane0]\n\
                 set_property RT_PLANE_FROM_DOMAIN [get_domains plane1] [create_plane plane1]\n\
                 set c [create_contract independent_planes]\n\
                 set_property RT_CONTRACT_PLANES [get_planes -glob {{plane*}}] $c\n\
                 set_property RT_CONTRACT_DISJOINT {{switch}} $c\n\
                 set_property RT_CONTRACT_SEVERITY warning $c\n\
                 set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/c_ra]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/left_b/uplink]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/sw_a/p_b]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_lb]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_lb]\n\
                 {pref_route_line}"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": objectives
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, mode);
        assert!(stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["feasible"] == true));
    }

    // 3. Non-optimum RT_PREFERRED_DEVICE rank tamper must be rejected.
    {
        let mut specs = make_specs();
        let mut srv2 = specs["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        srv2["id"] = json!("example.server-b.v1");
        specs["components"].as_array_mut().unwrap().push(srv2);
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire l, r;
  server left0(.uplink(l));
  server right0(.uplink(r));
  link_req c0(.a(l), .b(r));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_ALLOWED_DEVICES {{example.server.v1 example.server-b.v1}} [get_cells site/left0]\n\
                 set_property RT_PREFERRED_DEVICE {{example.server-b.v1 example.server.v1}} [get_cells site/left0]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c0]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/c0]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_DEVICE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
    }
}

#[test]
fn r5_defect_1_unconstrained_port_pool_require_mode_and_tamper() {
    use fabric_model::optical::ConstraintMode;

    let make_specs = || {
        let mut specs = specifications();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let comps = specs["components"].as_array_mut().unwrap();
        comps.push(json!({
            "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
            "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}
        }));
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" {
                c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
                c["terminals"][0]["modes"] = json!(["eth100", "eth200"]);
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
            }
            if c["id"] == STOCK_A || c["id"] == STOCK_B {
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(|t| {
                        t["modes"] = json!(["eth100", "eth200"]);
                    });
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
            }
        }
        let mut sw = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        sw["id"] = json!("example.sw-iso.v1");
        sw["kind"] = json!("switch");
        sw["switch_tier"] = json!("leaf");
        sw["interfaces"] = json!({
            "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
            "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}}
        });
        sw["terminals"] = json!([
            {"id":"pa0","logical_index":0,"modes":["eth200"],"connector":"LcDuplex"},
            {"id":"pa1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa_out","logical_index":2,"modes":["eth100","eth200"],"connector":"LcDuplex"}
        ]);
        comps.push(sw);
        specs
    };

    let base_hdl = r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, sa, sa_out, ra);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra;
  rack_mod r0(.la(la), .sa(sa), .sa_out(sa_out), .ra(ra));
  cable_a c_la(.a(la), .b(sa));
  __CRA__
endmodule
module design; site site(); endmodule
"#;

    for (with_link_req, stocks) in [
        (true, format!("{STOCK_A} {STOCK_B}")),
        (true, STOCK_A.to_owned()),
        (false, String::new()),
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), make_specs().to_string()).unwrap();
        let hdl = base_hdl.replace(
            "__CRA__",
            if with_link_req {
                "link_req c_ra(.a(sa_out), .b(ra));"
            } else {
                "cable_a c_ra(.a(sa_out), .b(ra));"
            },
        );
        fs::write(dir.path().join("design.v"), hdl).unwrap();
        let mut tcl = "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n".to_owned();
        if with_link_req {
            tcl.push_str(&format!(
                "set_property RT_ALLOWED_CABLE_STOCK {{{stocks}}} [get_cells site/c_ra]\n"
            ));
        }
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": []
            })
            .to_string(),
        )
        .unwrap();
        let stored = if with_link_req {
            verify_selected_parity_and_store(&entry, ConstraintMode::Strict)
        } else {
            verify_coupled_parity_returning(&entry, ConstraintMode::Strict)
        };
        assert_eq!(
            stored.producer["resolution"]["selected_ports"][0]["terminal"],
            "pa1"
        );
        assert!(stored.producer.get("preference_assessments").is_none());
    }

    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), make_specs().to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            base_hdl.replace("__CRA__", "cable_a c_ra(.a(sa_out), .b(ra));"),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_PREFERRED_MODE {eth200 eth100} [get_nets site/sa]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert!(stored.producer.get("preference_assessments").is_some());
    }
}

#[test]
fn r5_minor_1_unranked_stock_group_had_clean_tamper() {
    use fabric_model::optical::ConstraintMode;

    let mut specs = specifications();
    let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
    let comps = specs["components"].as_array_mut().unwrap();
    comps.push(json!({
        "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
        "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}
    }));
    for c in comps.iter_mut() {
        if c["id"] == "example.server.v1" {
            c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
        }
    }
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        dir.path().join("design.v"),
        r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, ra);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, ra;
  rack_mod r0(.la(la), .ra(ra));
  link_req c_ra(.a(la), .b(ra));
endmodule
module design; site site(); endmodule
"#,
    )
    .unwrap();
    // placement=0 (U=1) overlaps right_a (U=1) -> both stocks reject (!feasible).
    // placement=1 (U=5): STOCK_A (5m) warns against 8m distance, STOCK_B (9m) is clean and stops early!
    fs::write(
        dir.path().join("constraints.tcl"),
        format!(
            "set_property RT_ALLOWED_RACK_U {{1 5}} [get_cells site/r0/left_a]\n\
             set_property RT_RACK_U 1 [get_cells site/r0/right_a]\n\
             set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
             set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/left_a/uplink]\n\
             set_property RT_CONNECTOR_POSITION_MM {{9000 2000 1000}} [get_pins site/r0/right_a/uplink]\n"
        ),
    )
    .unwrap();
    let entry = dir.path().join("design.json");
    fs::write(
        &entry,
        json!({
            "format":"computwin.design.v1","top":"design","sources":["design.v"],
            "specifications":["devices.json"],"constraints":["constraints.tcl"],
            "objectives": []
        })
        .to_string(),
    )
    .unwrap();
    let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Warn);
    let candidates = stored.producer["resolution"]["candidates"]
        .as_array()
        .unwrap();
    assert_eq!(candidates.len(), 4);
    assert_eq!(candidates[0]["feasible"], false);
    assert_eq!(candidates[1]["feasible"], false);
    assert_eq!(candidates[2]["feasible"], false);
    assert_eq!(candidates[3]["feasible"], true);
    assert_eq!(
        candidates[3]["constraint_warnings"].as_u64().unwrap_or(0),
        0
    );
}

#[test]
fn r5_defect_2_port_pref_plus_require_mode_and_hard_requirements() {
    use fabric_model::optical::ConstraintMode;

    let make_specs = |pa0_compatible: bool| {
        let mut specs = specifications();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let comps = specs["components"].as_array_mut().unwrap();
        comps.push(json!({
            "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
            "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}
        }));
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" {
                c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
                c["terminals"][0]["modes"] = json!(["eth100", "eth200"]);
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
            }
            if c["id"] == STOCK_A {
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(|t| {
                        t["modes"] = json!(["eth200"]);
                    });
                c["modes"] = json!([
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
            }
            if c["id"] == STOCK_B {
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(|t| {
                        t["modes"] = json!(["eth100", "eth200"]);
                    });
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
            }
        }
        let mut sw = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        sw["id"] = json!("example.sw-iso.v1");
        sw["kind"] = json!("switch");
        sw["switch_tier"] = json!("leaf");
        sw["interfaces"] = json!({
            "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
            "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}}
        });
        let pa0_modes = if pa0_compatible {
            json!(["eth100", "eth200"])
        } else {
            json!(["eth200"])
        };
        sw["terminals"] = json!([
            {"id":"pa0","logical_index":0,"modes":pa0_modes,"connector":"LcDuplex"},
            {"id":"pa1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa_out","logical_index":2,"modes":["eth100","eth200"],"connector":"LcDuplex"}
        ]);
        comps.push(sw);
        specs
    };

    let base_hdl = r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-b.v1" *) module cable_b(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, sa, sa_out, ra);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra;
  rack_mod r0(.la(la), .sa(sa), .sa_out(sa_out), .ra(ra));
  cable_b c_la(.a(la), .b(sa));
  __CRA__
endmodule
module design; site site(); endmodule
"#;

    // 1. RT_PREFERRED_PORT + RT_REQUIRE_MODE without link_request (pa0 mismatch & pa0 compatible).
    for pa0_compatible in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(pa0_compatible).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            base_hdl.replace("__CRA__", "cable_b c_ra(.a(sa_out), .b(ra));"),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert_eq!(
            stored.producer["resolution"]["selected_ports"][0]["terminal"],
            if pa0_compatible { "pa0" } else { "pa1" }
        );
    }

    // 2. RT_PREFERRED_PORT + RT_REQUIRE_MODE with link_request (STOCK_A fails eth100, STOCK_B passes).
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(false).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            base_hdl.replace("__CRA__", "link_req c_ra(.a(sa_out), .b(ra));"),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
                 set_property RT_REQUIRE_MODE eth100 [get_nets site/sa_out]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_selected_parity_and_store(&entry, ConstraintMode::Strict);
        assert_eq!(
            stored.producer["resolution"]["selected_ports"][0]["terminal"],
            "pa1"
        );
    }

    // 3. Non-pool concrete 2-mode c_ra with RT_REQUIRE_MODE / RT_MIN_RATE_BPS / RT_MAX_LENGTH_MM + RT_PREFERRED_PORT.
    for clause in [
        "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa_out]",
        "set_property RT_MIN_RATE_BPS 150000000000 [get_nets site/sa_out]",
        "set_property RT_MAX_LENGTH_MM 10000 [get_nets site/sa_out]\nset_property RT_REQUIRE_MODE eth100 [get_nets site/sa_out]",
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(true).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            base_hdl.replace("__CRA__", "cable_b c_ra(.a(sa_out), .b(ra));"),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 {clause}\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
    }

    // 4. RT_PREFERRED_RACK_U + RT_REQUIRE_MODE on non-pool concrete 2-mode cable.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(true).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.stock-b.v1" *) module cable_b(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, ra);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, ra;
  rack_mod r0(.la(la), .ra(ra));
  cable_b c0(.a(la), .b(ra));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_ALLOWED_RACK_U {1 3} [get_cells site/r0/left_a]\n\
             set_property RT_PREFERRED_RACK_U {3 1} [get_cells site/r0/left_a]\n\
             set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
             set_property RT_REQUIRE_MODE eth100 [get_nets site/la]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_RACK_U"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
    }

    // 5. (ObjectKind::Net) RT_PREFERRED_CABLE_STOCK + RT_REQUIRE_MODE (concrete 2-mode cable,
    //    plus missing-objective parity checks for both RT_PREFERRED_PORT and (Net) RT_PREFERRED_CABLE_STOCK).
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(true).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.stock-b.v1" *) module cable_b(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, ra;
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
  cable_b c0(.a(la), .b(ra));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_nets site/la]\n\
                 set_property RT_REQUIRE_MODE eth100 [get_nets site/la]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, ConstraintMode::Strict);

        // Missing-objective check for (Net) RT_PREFERRED_CABLE_STOCK + RT_REQUIRE_MODE.
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": []
            })
            .to_string(),
        )
        .unwrap();
        let out = tempfile::tempdir().unwrap();
        let term_err = physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
            .err()
            .unwrap();
        assert!(
            !fabric_engine::build::uncomposed::is_uncomposed(&term_err),
            "{term_err:#}"
        );
        assert!(
            format!("{term_err:#}").contains(
                "authored preference RT_PREFERRED_CABLE_STOCK requires its manifest objective"
            ),
            "{term_err:#}"
        );
    }

    // Missing-objective check for RT_PREFERRED_PORT + RT_REQUIRE_MODE.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(true).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            base_hdl.replace("__CRA__", "cable_b c_ra(.a(sa_out), .b(ra));"),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": []
            })
            .to_string(),
        )
        .unwrap();
        let out = tempfile::tempdir().unwrap();
        let term_err = physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
            .err()
            .unwrap();
        assert!(
            !fabric_engine::build::uncomposed::is_uncomposed(&term_err),
            "{term_err:#}"
        );
        assert!(
            format!("{term_err:#}")
                .contains("authored preference RT_PREFERRED_PORT requires its manifest objective"),
            "{term_err:#}"
        );
    }
}

#[test]
fn r5_defect_3_port_mode_allowed_stock_and_non_pool_mode_parity() {
    use fabric_model::optical::ConstraintMode;

    let make_specs = |pa0_mismatch: bool| {
        let mut specs = specifications();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let comps = specs["components"].as_array_mut().unwrap();
        comps.push(json!({
            "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
            "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}
        }));
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" {
                c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
                c["terminals"][0]["modes"] = json!(["eth100", "eth200"]);
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
            }
            if c["id"] == STOCK_A || c["id"] == STOCK_B {
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(|t| {
                        t["modes"] = json!(["eth100", "eth200"]);
                    });
                c["modes"] = json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
            }
        }
        let mut sw = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        sw["id"] = json!("example.sw-iso.v1");
        sw["kind"] = json!("switch");
        sw["switch_tier"] = json!("leaf");
        sw["interfaces"] = json!({
            "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
            "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}}
        });
        let pa0_modes = if pa0_mismatch {
            json!(["eth200"])
        } else {
            json!(["eth100", "eth200"])
        };
        sw["terminals"] = json!([
            {"id":"pa0","logical_index":0,"modes":pa0_modes,"connector":"LcDuplex"},
            {"id":"pa1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa_out","logical_index":2,"modes":["eth100","eth200"],"connector":"LcDuplex"}
        ]);
        comps.push(sw);
        specs
    };

    let base_hdl = r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, sa, sa_out, ra);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra;
  rack_mod r0(.la(la), .sa(sa), .sa_out(sa_out), .ra(ra));
  cable_a c_la(.a(la), .b(sa));
  __CRA__
endmodule
module design; site site(); endmodule
"#;

    // 1. Challenger R4 Defect 3 (Caveat 3): Port + Mode + AllowedCableStock {STOCK_A, STOCK_B}
    //    without RT_PREFERRED_CABLE_STOCK across pa0_mismatch=true/false x Strict/Warn + tampers.
    for pa0_mismatch in [true, false] {
        for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(
                dir.path().join("devices.json"),
                make_specs(pa0_mismatch).to_string(),
            )
            .unwrap();
            fs::write(
                dir.path().join("design.v"),
                base_hdl.replace("__CRA__", "link_req c_ra(.a(sa_out), .b(ra));"),
            )
            .unwrap();
            fs::write(
                dir.path().join("constraints.tcl"),
                format!(
                    "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                     set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa_out]\n\
                     set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
                ),
            )
            .unwrap();
            let entry = dir.path().join("design.json");
            fs::write(
                &entry,
                json!({
                    "format":"computwin.design.v1","top":"design","sources":["design.v"],
                    "specifications":["devices.json"],"constraints":["constraints.tcl"],
                    "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]
                })
                .to_string(),
            )
            .unwrap();
            verify_coupled_parity_returning(&entry, mode);
        }
    }

    // 2. Singleton AllowedCableStock {STOCK_A} and concrete non-pool cable_a c_ra (Port + Mode).
    for (is_link_req, pa0_mismatch) in [(true, true), (true, false), (false, true), (false, false)]
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(pa0_mismatch).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            base_hdl.replace(
                "__CRA__",
                if is_link_req {
                    "link_req c_ra(.a(sa_out), .b(ra));"
                } else {
                    "cable_a c_ra(.a(sa_out), .b(ra));"
                },
            ),
        )
        .unwrap();
        let stock_line = if is_link_req {
            format!("set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/c_ra]\n")
        } else {
            String::new()
        };
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa_out]\n\
                 {stock_line}"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
    }

    // 3. Port + Mode + AllowedCableStock + Route (RT_REQUIRED_ROUTE and + RT_PREFERRED_ROUTE).
    for with_pref_route in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(true).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            base_hdl.replace("__CRA__", "link_req c_ra(.a(sa_out), .b(ra));"),
        )
        .unwrap();
        let pref_route_line = if with_pref_route {
            "set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells site/c_ra]\n"
        } else {
            ""
        };
        let objectives = if with_pref_route {
            json!([
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_MODE",
                "RT_PREFERRED_ROUTE"
            ])
        } else {
            json!(["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"])
        };
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa_out]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 {pref_route_line}"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": objectives
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
    }

    // 4. Mode + AllowedCableStock (Strict/Warn, 1 & 2 slots, plus RT_REQUIRED_ROUTE + scoped RT_PREFERRED_MODE).
    {
        let pair_hdl = r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
module pair;
  wire l, r;
  server left0(.uplink(l));
  server right0(.uplink(r));
  link_req link0(.a(l), .b(r));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  pair p0();
  pair p1();
endmodule
module design; site site(); endmodule
"#;
        for two_slots in [false, true] {
            for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
                let dir = tempfile::tempdir().unwrap();
                fs::write(
                    dir.path().join("devices.json"),
                    make_specs(false).to_string(),
                )
                .unwrap();
                fs::write(dir.path().join("design.v"), pair_hdl).unwrap();
                let second_slot = if two_slots {
                    format!("{STOCK_A} {STOCK_B}")
                } else {
                    STOCK_A.to_owned()
                };
                fs::write(
                    dir.path().join("constraints.tcl"),
                    format!(
                        "current_block pair {{\n\
                           set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets l]\n\
                         }}\n\
                         set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/p0/left0/uplink]\n\
                         set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/p0/right0/uplink]\n\
                         set_property RT_ROUTE_POLICY fixed [get_cells site/p0/link0]\n\
                         set_property RT_REQUIRED_ROUTE {{{{b0x b0y b0z}}}} [get_cells site/p0/link0]\n\
                         set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/p0/link0]\n\
                         set_property RT_ALLOWED_CABLE_STOCK {{{second_slot}}} [get_cells site/p1/link0]\n"
                    ),
                )
                .unwrap();
                let entry = dir.path().join("design.json");
                fs::write(
                    &entry,
                    json!({
                        "format":"computwin.design.v1","top":"design","sources":["design.v"],
                        "specifications":["devices.json"],"constraints":["constraints.tcl"],
                        "objectives": ["RT_PREFERRED_MODE"]
                    })
                    .to_string(),
                )
                .unwrap();
                verify_coupled_parity_returning(&entry, mode);
            }
        }
    }

    // 5. RT_PREFERRED_MODE + orthogonal non-mode clauses (RT_ALLOWED_RACK_U, RT_REQUIRED_ROUTE, RT_PHYSICAL_PORT).
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            make_specs(false).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            base_hdl.replace("__CRA__", "cable_a c_ra(.a(sa_out), .b(ra));"),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PHYSICAL_PORT pa1 [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_ALLOWED_RACK_U {1 3} [get_cells site/r0/left_a]\n\
             set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
             set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
             set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/r0/sw_a/p_a_out]\n\
             set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/r0/right_a/uplink]\n\
             set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
             set_property RT_REQUIRED_ROUTE {{a0x a0y}} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_MODE {eth200 eth100} [get_nets site/sa_out]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
    }
}

fn r6_caveat2_specs(pa0_modes: &[&str], pa1_modes: &[&str]) -> Value {
    let mut specs = specifications();
    let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
    let comps = specs["components"].as_array_mut().unwrap();
    comps.push(json!({
        "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
        "facts":{"rack_units":{"value":{"literal":12},"unit":"rack_units"}}
    }));
    for c in comps.iter_mut() {
        if c["id"] == "example.server.v1" {
            c["facts"] = json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
            c["terminals"][0]["modes"] = json!(["eth100", "eth200"]);
            c["modes"] = json!([
                {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
            ]);
        }
        if c["id"] == STOCK_A || c["id"] == STOCK_B {
            c["terminals"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .for_each(|t| {
                    t["modes"] = json!(["eth100", "eth200"]);
                });
            c["modes"] = json!([
                {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
            ]);
        }
    }
    let mut sw = comps
        .iter()
        .find(|c| c["id"] == "example.server.v1")
        .unwrap()
        .clone();
    sw["id"] = json!("example.sw-iso.v1");
    sw["kind"] = json!("switch");
    sw["switch_tier"] = json!("leaf");
    sw["interfaces"] = json!({
        "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
        "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}}
    });
    sw["terminals"] = json!([
        {"id":"pa0","logical_index":0,"modes":pa0_modes,"connector":"LcDuplex"},
        {"id":"pa1","logical_index":1,"modes":pa1_modes,"connector":"LcDuplex"},
        {"id":"pa_out","logical_index":2,"modes":["eth100","eth200"],"connector":"LcDuplex"}
    ]);
    comps.push(sw);
    specs
}

fn r6_caveat2_base_hdl() -> &'static str {
    r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, sa, sa_out, ra);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra;
  rack_mod r0(.la(la), .sa(sa), .sa_out(sa_out), .ra(ra));
  cable_a c_la(.a(la), .b(sa));
  link_req c_ra(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#
}

#[test]
fn r6_caveat2_require_mode_on_pool_cable_strict_warn_and_tampers() {
    use fabric_model::optical::ConstraintMode;

    for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth200"], &["eth100"]).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa_out]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, mode);
        assert_eq!(
            stored.producer["resolution"]["selected_ports"][0]["terminal"],
            "pa1"
        );
        let cands = stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap();
        assert_eq!(cands.len(), 4);
        assert_eq!(cands[0]["feasible"], false);
        assert_eq!(cands[1]["feasible"], false);
        assert_eq!(cands[2]["feasible"], true);
    }
}

#[test]
fn r6_caveat2_pref_mode_on_pool_cable_2obj_3obj_and_tampers() {
    use fabric_model::optical::ConstraintMode;

    // 2-objective permutations: RT_PREFERRED_MODE + RT_PREFERRED_PORT
    for objs in [
        vec!["RT_PREFERRED_MODE", "RT_PREFERRED_PORT"],
        vec!["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"],
    ] {
        for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(
                dir.path().join("devices.json"),
                r6_caveat2_specs(&["eth100"], &["eth200"]).to_string(),
            )
            .unwrap();
            fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
            fs::write(
                dir.path().join("constraints.tcl"),
                format!(
                    "set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa]\n\
                     set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                     set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
                ),
            )
            .unwrap();
            let entry = dir.path().join("design.json");
            fs::write(
                &entry,
                json!({
                    "format":"computwin.design.v1","top":"design","sources":["design.v"],
                    "specifications":["devices.json"],"constraints":["constraints.tcl"],
                    "objectives": objs
                })
                .to_string(),
            )
            .unwrap();
            let stored = verify_coupled_parity_returning(&entry, mode);
            let expected_port = if objs[0] == "RT_PREFERRED_MODE" {
                "pa1"
            } else {
                "pa0"
            };
            assert_eq!(
                stored.producer["resolution"]["selected_ports"][0]["terminal"],
                expected_port
            );
        }
    }

    // All 6 permutations of 3-objective Port + Mode + Stock where "site/c_ra" < "site/sa"
    let perms = [
        [
            "RT_PREFERRED_MODE",
            "RT_PREFERRED_PORT",
            "RT_PREFERRED_CABLE_STOCK",
        ],
        [
            "RT_PREFERRED_MODE",
            "RT_PREFERRED_CABLE_STOCK",
            "RT_PREFERRED_PORT",
        ],
        [
            "RT_PREFERRED_PORT",
            "RT_PREFERRED_MODE",
            "RT_PREFERRED_CABLE_STOCK",
        ],
        [
            "RT_PREFERRED_PORT",
            "RT_PREFERRED_CABLE_STOCK",
            "RT_PREFERRED_MODE",
        ],
        [
            "RT_PREFERRED_CABLE_STOCK",
            "RT_PREFERRED_MODE",
            "RT_PREFERRED_PORT",
        ],
        [
            "RT_PREFERRED_CABLE_STOCK",
            "RT_PREFERRED_PORT",
            "RT_PREFERRED_MODE",
        ],
    ];
    for objs in perms {
        for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(
                dir.path().join("devices.json"),
                r6_caveat2_specs(&["eth100"], &["eth200"]).to_string(),
            )
            .unwrap();
            fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
            fs::write(
                dir.path().join("constraints.tcl"),
                format!(
                    "set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa]\n\
                     set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                     set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                     set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
                ),
            )
            .unwrap();
            let entry = dir.path().join("design.json");
            fs::write(
                &entry,
                json!({
                    "format":"computwin.design.v1","top":"design","sources":["design.v"],
                    "specifications":["devices.json"],"constraints":["constraints.tcl"],
                    "objectives": objs
                })
                .to_string(),
            )
            .unwrap();
            let stored = verify_coupled_parity_returning(&entry, mode);
            let pa = stored.producer["preference_assessments"]
                .as_array()
                .unwrap();
            assert_eq!(pa.len(), 2);
            assert_eq!(pa[0]["property"], "PreferredMode");
            assert_eq!(pa[0]["target"], "site/sa");
            assert_eq!(pa[1]["property"], "PreferredCableStock");
            assert_eq!(pa[1]["target"], "site/c_ra");
        }
    }
}

#[test]
fn r6_caveat2_multi_request_scoped_block_and_root_net_set() {
    use fabric_model::optical::ConstraintMode;

    // 1. requests.len() == 2 ("site/c_ra" < "site/c_zb" < "site/sa")
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth100"], &["eth200"]).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, sa, sa_out, ra, lb, rb);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
  server left_b(.uplink(lb));
  server right_b(.uplink(rb));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra, lb, rb;
  rack_mod r0(.la(la), .sa(sa), .sa_out(sa_out), .ra(ra), .lb(lb), .rb(rb));
  cable_a c_la(.a(la), .b(sa));
  link_req c_ra(.a(sa_out), .b(ra));
  link_req c_zb(.a(lb), .b(rb));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_zb]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_zb]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE", "RT_PREFERRED_PORT", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        let pa = stored.producer["preference_assessments"]
            .as_array()
            .unwrap();
        assert_eq!(pa.len(), 3);
        assert_eq!(pa[0]["property"], "PreferredMode");
        assert_eq!(pa[1]["property"], "PreferredCableStock");
        assert_eq!(pa[1]["target"], "site/c_ra");
        assert_eq!(pa[2]["property"], "PreferredCableStock");
        assert_eq!(pa[2]["target"], "site/c_zb");
    }

    // 2a. Scoped current_block RT_PREFERRED_MODE + Port + Stock
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth100"], &["eth200"]).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
module pod(inout wire sa_out);
  wire la, sa;
  server left_a(.uplink(la));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out));
  cable_a c_la(.a(la), .b(sa));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire sa_out, ra;
  pod pod0(.sa_out(sa_out));
  server right_a(.uplink(ra));
  link_req c_ra(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "current_block pod {{\n\
                   set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets sa]\n\
                 }}\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/pod0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE", "RT_PREFERRED_PORT", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert_eq!(
            stored.producer["resolution"]["selected_ports"][0]["terminal"],
            "pa1"
        );
    }

    // 2b. Root net-set RT_PREFERRED_MODE (-glob) + Port + Stock
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth100"], &["eth200"]).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets -glob *sa*]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE", "RT_PREFERRED_PORT", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert_eq!(
            stored.producer["resolution"]["selected_ports"][0]["terminal"],
            "pa1"
        );
    }
}

#[test]
fn r6_caveat2_multi_pin_swap_repeated_pod_nic_4obj_5obj_optical_and_early_mismatch() {
    use fabric_model::optical::ConstraintMode;

    // 1. Multi-pin swap p[1:0] on one switch owner (winner swaps ports[0]=pa1, ports[1]=pa0 vs candidate ports[0]=pa0, ports[1]=pa1)
    {
        let mut specs = r6_caveat2_specs(&["eth100"], &["eth200"]);
        let comps = specs["components"].as_array_mut().unwrap();
        let sw = comps
            .iter_mut()
            .find(|c| c["id"] == "example.sw-iso.v1")
            .unwrap();
        sw["interfaces"]["p_a"] = json!({
            "direction":"inout","granularity":"link",
            "binding":{"kind":"pool","width":2,"allowed":["pa0","pa1"]}
        });
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire [1:0] p_a, inout wire p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la0, la1, sa0, sa1, sa_out, ra;
  server left0(.uplink(la0));
  server left1(.uplink(la1));
  server right_a(.uplink(ra));
  sw_iso sw_a(.p_a({sa1, sa0}), .p_a_out(sa_out));
  cable_a c_la0(.a(la0), .b(sa0));
  cable_a c_la1(.a(la1), .b(sa1));
  link_req c_ra(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins {{site/sw_a/p_a[0]}}]\n\
                 set_property RT_PREFERRED_PORT {{pa1 pa0}} [get_pins {{site/sw_a/p_a[1]}}]\n\
                 set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa0]\n\
                 set_property RT_PREFERRED_MODE {{eth100 eth200}} [get_nets site/sa1]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE", "RT_PREFERRED_PORT"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        let selected_ports = stored.producer["resolution"]["selected_ports"]
            .as_array()
            .unwrap();
        assert_eq!(selected_ports[0]["terminal"], "pa1");
        assert_eq!(selected_ports[1]["terminal"], "pa0");
    }

    // 2. Repeated pods sharing TermKey in model.sqlite (winner binds both pods to pa1, non-winning binds one pod to pa0)
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth200"], &["eth100"]).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
module pod(inout wire sa_out);
  wire la, sa;
  server left_a(.uplink(la));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out));
  cable_a c_la(.a(la), .b(sa));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire sa_out0, sa_out1, ra0, ra1;
  pod pod0(.sa_out(sa_out0));
  pod pod1(.sa_out(sa_out1));
  server right0(.uplink(ra0));
  server right1(.uplink(ra1));
  link_req c_ra(.a(sa_out0), .b(ra0));
  cable_a c_unused(.a(sa_out1), .b(ra1));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_REQUIRE_MODE eth100 [get_nets site/pod0/sa]\n\
                 set_property RT_REQUIRE_MODE eth100 [get_nets site/pod1/sa]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/pod0/sw_a/p_a]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/pod1/sw_a/p_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa_out0]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        let selected_ports = stored.producer["resolution"]["selected_ports"]
            .as_array()
            .unwrap();
        assert_eq!(selected_ports[0]["terminal"], "pa1");
        assert_eq!(selected_ports[1]["terminal"], "pa1");
    }

    // 3. Wrapped NicController inside Computer (multi-hop ExportMap + PinsOf)
    for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
        let mut specs = r6_caveat2_specs(&["eth100"], &["eth100"]);
        let comps = specs["components"].as_array_mut().unwrap();
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" {
                c["source"]["title"] = json!("Configured fixture server");
                c["modes"] = json!([
                    {
                        "id":"eth100","protocol":"ethernet",
                        "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                        "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
                    },
                    {
                        "id":"eth200","protocol":"ethernet",
                        "rate_bps":{"literal":200000000000u64},"lanes":{"literal":1},
                        "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
                    }
                ]);
            }
            if c["id"] == STOCK_A || c["id"] == STOCK_B {
                c["source"]["title"] = json!("Configured fixture cable");
                c["cable"]["attenuation"] = json!({
                    "value":{"literal":500000},
                    "unit":"millidecibels_per_kilometer"
                });
            }
        }
        let mut nic = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        nic["id"] = json!("example.nic-pool.v1");
        nic["kind"] = json!("nic_controller");
        nic["modes"] = json!([
            {
                "id":"eth100","protocol":"ethernet",
                "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
            }
        ]);
        nic["interfaces"] = json!({
            "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["n0","n1"]}}
        });
        nic["terminals"] = json!([
            {"id":"n0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"n1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"}
        ]);
        nic.as_object_mut().unwrap().remove("facts");
        comps.push(nic);

        let mut host = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        host["id"] = json!("example.host-wrap.v1");
        host["modes"] = json!([
            {
                "id":"eth100","protocol":"ethernet",
                "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
            }
        ]);
        host["interfaces"] = json!({
            "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["u_exp"]}}
        });
        host["terminals"] = json!([{
            "id":"u_exp","logical_index":0,"modes":["eth100"],"connector":"LcDuplex",
            "export":{"instance":["nic"],"interface":"uplink","bit":0}
        }]);
        comps.push(host);

        let mut sw = comps
            .iter()
            .find(|c| c["id"] == "example.sw-iso.v1")
            .unwrap()
            .clone();
        sw["id"] = json!("example.sw-fixed.v1");
        sw["source"]["title"] = json!("Configured fixture switch");
        sw["modes"] = json!([
            {
                "id":"eth100","protocol":"ethernet",
                "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
            }
        ]);
        sw["interfaces"] = json!({
            "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_in"]}},
            "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}}
        });
        sw["terminals"] = json!([
            {"id":"pa_in","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa_out","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"}
        ]);
        comps.push(sw);

        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.nic-pool.v1" *) module nic_ctrl(inout wire uplink); endmodule
(* rt_spec = "example.host-wrap.v1" *) module host_wrap(inout wire uplink);
  nic_ctrl nic(.uplink(uplink));
endmodule
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-fixed.v1" *) module sw_fixed(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire ha, sa, sa_out, ra;
  host_wrap h0(.uplink(ha));
  sw_fixed sw_a(.p_a(sa), .p_a_out(sa_out));
  server r1(.uplink(ra));
  cable_a c_la(.a(ha), .b(sa));
  link_req c_ra(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_PORT {{n1 n0}} [get_pins site/h0/nic/uplink]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_MODE {{eth100}} [get_nets site/sa_out]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, mode);
        assert_eq!(
            stored.producer["resolution"]["selected_ports"][0]["terminal"],
            "n1"
        );
    }

    // 4. 4-obj Port + Mode + Rack + Stock and Port + Mode + Route + Stock
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth100"], &["eth200"]).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE", "RT_PREFERRED_RACK_U", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
    }
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth100"], &["eth200"]).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
    }

    // 5. Optical capability difference between pa0 and pa1 (pa0 fails strict optical budget / warns under Warn)
    for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
        let mut specs = r6_caveat2_specs(&["eth100_low"], &["eth100"]);
        let comps = specs["components"].as_array_mut().unwrap();
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" {
                c["source"]["title"] = json!("Configured fixture server");
                c["modes"] = json!([
                    {
                        "id":"eth100","protocol":"ethernet",
                        "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                        "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
                    },
                    {
                        "id":"eth200","protocol":"ethernet",
                        "rate_bps":{"literal":200000000000u64},"lanes":{"literal":1},
                        "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
                    }
                ]);
            }
            if c["id"] == STOCK_A || c["id"] == STOCK_B {
                c["source"]["title"] = json!("Configured fixture cable");
                c["cable"]["attenuation"] = json!({
                    "value":{"literal":500000},
                    "unit":"millidecibels_per_kilometer"
                });
            }
            if c["id"] == "example.sw-iso.v1" {
                c["source"]["title"] = json!("Configured fixture switch");
                c["modes"] = json!([
                    {
                        "id":"eth100_low","protocol":"ethernet",
                        "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                        "max_channel_insertion_loss":{"value":{"literal":500},"unit":"millidecibels"}
                    },
                    {
                        "id":"eth100","protocol":"ethernet",
                        "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                        "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
                    },
                    {
                        "id":"eth200","protocol":"ethernet",
                        "rate_bps":{"literal":200000000000u64},"lanes":{"literal":1},
                        "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
                    }
                ]);
            }
        }
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_PREFERRED_MODE {{eth100}} [get_nets site/sa_out]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, mode);
        assert_eq!(
            stored.producer["resolution"]["selected_ports"][0]["terminal"],
            "pa1"
        );
        if mode == ConstraintMode::Warn {
            assert_eq!(
                stored.producer["resolution"]["candidates"][0]["constraint_warnings"],
                1
            );
            assert!(stored.producer["resolution"]["candidates"][2]
                .get("constraint_warnings")
                .is_none());
        } else {
            assert_eq!(
                stored.producer["resolution"]["candidates"][0]["feasible"],
                false
            );
        }
    }

    // 6. Early mating::check connector mismatch on pa0 alongside valid pa1
    {
        let mut specs = r6_caveat2_specs(&["eth100"], &["eth100"]);
        let comps = specs["components"].as_array_mut().unwrap();
        let sw = comps
            .iter_mut()
            .find(|c| c["id"] == "example.sw-iso.v1")
            .unwrap();
        sw["terminals"][0]["connector"] = json!("Mpo12");
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_PREFERRED_MODE {{eth100}} [get_nets site/sa_out]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_selected_parity_and_store(&entry, ConstraintMode::Strict);
        assert_eq!(
            stored.producer["resolution"]["selected_ports"][0]["terminal"],
            "pa1"
        );
        let cands = stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap();
        assert_eq!(cands.len(), 3);
        assert_eq!(cands[0]["feasible"], false);
    }
}

#[test]
fn bug_a_net_only_stock_plus_mode_verifies_and_rejects_mode_tampers() {
    use fabric_model::optical::ConstraintMode;

    for objectives in [
        vec!["RT_PREFERRED_MODE", "RT_PREFERRED_CABLE_STOCK"],
        vec!["RT_PREFERRED_CABLE_STOCK", "RT_PREFERRED_MODE"],
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth100"], &["eth200"]).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa;
  server left_a(.uplink(la));
  server right_a(.uplink(sa));
  cable_a c_la(.a(la), .b(sa));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_nets site/la]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": objectives
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert!(stored.producer["resolution"]["objectives"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o == "RT_PREFERRED_MODE"));
    }
}

#[test]
fn bug_a_net_and_cell_stock_plus_port_mode_stock_verifies_and_rejects_tampers() {
    use fabric_model::optical::ConstraintMode;

    for two_cell_stocks in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth100"], &["eth200"]).to_string(),
        )
        .unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra;
  server left_a(.uplink(la));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out));
  server right_a(.uplink(ra));
  cable_a c_la(.a(la), .b(sa));
  link_req a_link(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        let allowed = if two_cell_stocks {
            format!("{STOCK_A} {STOCK_B}")
        } else {
            STOCK_A.to_owned()
        };
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/sw_a/p_a]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_nets site/la]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{allowed}}} [get_cells site/a_link]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/a_link]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE", "RT_PREFERRED_PORT", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert!(stored.producer["resolution"]["objectives"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o == "RT_PREFERRED_CABLE_STOCK"));
    }
}

#[test]
fn bug_a_delete_stock_mode_bindings_tamper_still_fails() {
    use fabric_model::optical::ConstraintMode;

    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("devices.json"),
        r6_caveat2_specs(&["eth100"], &["eth200"]).to_string(),
    )
    .unwrap();
    fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        format!(
            "set_property RT_PREFERRED_MODE {{eth200 eth100}} [get_nets site/sa]\n\
             set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
        ),
    )
    .unwrap();
    let entry = dir.path().join("design.json");
    fs::write(
        &entry,
        json!({
            "format":"computwin.design.v1","top":"design","sources":["design.v"],
            "specifications":["devices.json"],"constraints":["constraints.tcl"],
            "objectives": ["RT_PREFERRED_MODE", "RT_PREFERRED_CABLE_STOCK"]
        })
        .to_string(),
    )
    .unwrap();
    verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
}

#[test]
fn bug_b_5obj_dual_require_mode_and_short_fixed_route_parity_and_tampers() {
    use fabric_model::optical::ConstraintMode;

    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("devices.json"),
        r6_caveat2_specs(&["eth200"], &["eth100"]).to_string(),
    )
    .unwrap();
    fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        format!(
            "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
             set_property RT_PREFERRED_MODE {{eth100 eth200}} [get_nets site/sa_out]\n\
             set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
             set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/r0/left_a]\n\
             set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
             set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
             set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
             set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
             set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
             set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n\
             set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
        ),
    )
    .unwrap();
    let entry = dir.path().join("design.json");
    fs::write(
        &entry,
        json!({
            "format":"computwin.design.v1","top":"design","sources":["design.v"],
            "specifications":["devices.json"],"constraints":["constraints.tcl"],
            "objectives": [
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_MODE",
                "RT_PREFERRED_RACK_U",
                "RT_PREFERRED_ROUTE",
                "RT_PREFERRED_CABLE_STOCK"
            ]
        })
        .to_string(),
    )
    .unwrap();
    let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
    let cands = stored.producer["resolution"]["candidates"]
        .as_array()
        .unwrap();
    let pa0_short_route_idx = cands
        .iter()
        .position(|c| {
            c["ports"][0]["terminal"] == "pa0"
                && !c["placements"].as_array().unwrap().is_empty()
                && c["routes"][0]["segments"] == json!(["b0x", "b0y", "b0z"])
        })
        .unwrap();
    assert_eq!(cands[pa0_short_route_idx]["feasible"], false);
    assert!(
        cands[pa0_short_route_idx]["rejection"]
            .as_str()
            .unwrap()
            .contains("RT_REQUIRE_MODE"),
        "expected RT_REQUIRE_MODE rejection, got {:?}",
        cands[pa0_short_route_idx]["rejection"]
    );
    let pa1_short_route_idx = cands
        .iter()
        .position(|c| {
            c["ports"][0]["terminal"] == "pa1"
                && c["feasible"] == false
                && c["routes"][0]["segments"] == json!(["b0x", "b0y", "b0z"])
        })
        .unwrap();
    assert!(cands[pa1_short_route_idx]["rejection"]
        .as_str()
        .unwrap()
        .contains("shorter than assigned route"));
}

#[test]
fn bug_b_b1_b2b_rack_overlap_with_stock_and_route_parity_and_tampers() {
    use fabric_model::optical::ConstraintMode;

    // 1. B1 (5-obj Port + Mode + Rack + Route + Stock) with RT_ALLOWED_RACK_U {5 1} vs RT_RACK_U 5.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth200"], &["eth100"]).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
                 set_property RT_PREFERRED_MODE {{eth100 eth200}} [get_nets site/sa_out]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{5 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{5 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": [
                    "RT_PREFERRED_PORT",
                    "RT_PREFERRED_MODE",
                    "RT_PREFERRED_RACK_U",
                    "RT_PREFERRED_ROUTE",
                    "RT_PREFERRED_CABLE_STOCK"
                ]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        let cands = stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap();
        assert_eq!(cands.len(), 16);
        let pa1_overlap_cands: Vec<_> = cands
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c["ports"][0]["terminal"] == "pa1" && c["placements"][0]["start_u"] == 5
            })
            .collect();
        assert_eq!(pa1_overlap_cands.len(), 4);
        for (idx, c) in &pa1_overlap_cands {
            assert_eq!(c["feasible"], false, "cand {idx}");
            assert!(
                c["routes"].as_array().is_some_and(|r| !r.is_empty()),
                "cand {idx} lost routes: {c}"
            );
            assert!(
                c["rejection"].as_str().unwrap().contains("overlap"),
                "cand {idx}: {:?}",
                c["rejection"]
            );
        }
        let pa0_overlap_idx = cands
            .iter()
            .position(|c| {
                c["ports"][0]["terminal"] == "pa0"
                    && c["placements"][0]["start_u"] == 5
                    && c["routes"][0]["segments"] == json!(["b0x", "b0y", "b0z"])
            })
            .unwrap();
        assert!(cands[pa0_overlap_idx]["rejection"]
            .as_str()
            .unwrap()
            .contains("RT_REQUIRE_MODE"));
    }

    // 2. B2b (4-obj Mode + Rack + Route + Stock, NO Port, NO RT_REQUIRE_MODE)
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth100"], &["eth100"]).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_MODE {{eth100 eth200}} [get_nets site/sa_out]\n\
                 set_property RT_PHYSICAL_PORT pa1 [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{5 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{5 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": [
                    "RT_PREFERRED_MODE",
                    "RT_PREFERRED_RACK_U",
                    "RT_PREFERRED_ROUTE",
                    "RT_PREFERRED_CABLE_STOCK"
                ]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        let cands = stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap();
        assert_eq!(cands.len(), 8);
        let overlap_short_idx = cands
            .iter()
            .position(|c| {
                c["placements"][0]["start_u"] == 5
                    && c["routes"][0]["segments"] == json!(["b0x", "b0y", "b0z"])
            })
            .unwrap();
        assert_eq!(cands[overlap_short_idx]["feasible"], false);
        assert!(cands[overlap_short_idx]["rejection"]
            .as_str()
            .unwrap()
            .contains("overlap"));
    }

    // 3. Capacity overflow in 5-obj (RT_ALLOWED_RACK_U {12 1} in 12U rack with 2U server -> 12..13 > 12,
    //    `rack_placement: None`) + capacity tampers.
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth200"], &["eth100"]).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
                 set_property RT_PREFERRED_MODE {{eth100 eth200}} [get_nets site/sa_out]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{12 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{12 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": [
                    "RT_PREFERRED_PORT",
                    "RT_PREFERRED_MODE",
                    "RT_PREFERRED_RACK_U",
                    "RT_PREFERRED_ROUTE",
                    "RT_PREFERRED_CABLE_STOCK"
                ]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        let cands = stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap();
        assert_eq!(cands.len(), 16);
        let cap_short_idx = cands
            .iter()
            .position(|c| {
                c["ports"][0]["terminal"] == "pa1"
                    && c["placements"][0]["start_u"] == 12
                    && c["routes"][0]["segments"] == json!(["b0x", "b0y", "b0z"])
            })
            .unwrap();
        assert!(cands[cap_short_idx]["rejection"]
            .as_str()
            .unwrap()
            .starts_with("permitted rack placement on site/r0/left_a"));
    }

    // 4. Step::RackReach in 3-obj Port + Rack + Mode (`ranked-rack-pool`) with tampers.
    {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/ranked-rack-pool");
        let dir = tempfile::tempdir().unwrap();
        fs::copy(fixture.join("design.v"), dir.path().join("design.v")).unwrap();
        let mut specs: Value =
            serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
        let eth200 = json!({"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}});
        for c in specs["components"].as_array_mut().unwrap().iter_mut() {
            let id = c["id"].as_str().unwrap_or("").to_owned();
            if id == "face.rack.v1" {
                c["facts"]["rack_units"]["value"]["literal"] = json!(10);
            }
            if matches!(
                id.as_str(),
                "example.server.v1" | "example.stock-a.v1" | "face.switch.v1"
            ) {
                c["modes"].as_array_mut().unwrap().push(eth200.clone());
                for t in c["terminals"].as_array_mut().unwrap().iter_mut() {
                    if id == "face.switch.v1" && t["id"] == "p0" {
                        t["modes"] = json!(["eth200"]);
                    } else if id == "face.switch.v1" && t["id"] == "p1" {
                        t["modes"] = json!(["eth100"]);
                    } else {
                        t["modes"] = json!(["eth100", "eth200"]);
                    }
                }
            }
        }
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_ROW [get_cells site/row] [get_cells site/row/rack]\n\
             set_property RT_POSITION_MM {1000 2000 1000} [get_cells site/row/rack]\n\
             set_property RT_CONNECTOR_POSITION_MM {1000 2069 1600} [get_pins site/client/uplink]\n\
             set_property RT_ALLOWED_RACK_U {1 2 5} [get_cells site/row/rack/sw]\n\
             set_property RT_PREFERRED_RACK_U {2 1 5} [get_cells site/row/rack/sw]\n\
             set_property RT_PREFERRED_PORT {p0 p1} [get_pins site/row/rack/sw/p]\n\
             set_property RT_REQUIRE_MODE eth100 [get_nets site/client_pin]\n\
             set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/client_pin]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        let cands = stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap();
        assert_eq!(cands.len(), 6);
        let reach_idx = cands
            .iter()
            .position(|c| c["ports"][0]["terminal"] == "p1" && c["placements"][0]["start_u"] == 5)
            .unwrap();
        assert!(cands[reach_idx]["rejection"]
            .as_str()
            .unwrap()
            .contains("physical reach"));
        let non_winner_idx = cands
            .iter()
            .position(|c| c["ports"][0]["terminal"] == "p1" && c["placements"][0]["start_u"] == 1)
            .unwrap();
        assert_eq!(cands[non_winner_idx]["feasible"], true);
    }
}

#[test]
fn bug_b_cross_axis_priority_matrix() {
    use fabric_model::optical::ConstraintMode;

    // 1. RT_REQUIRE_MODE vs RackU overlap -> RT_REQUIRE_MODE wins (Priority 5 beats Priority 7)
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth200"], &["eth100"]).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
                 set_property RT_PREFERRED_MODE {{eth100 eth200}} [get_nets site/sa_out]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{5 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{5 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE", "RT_PREFERRED_RACK_U", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        let cands = stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap();
        assert!(cands[0]["rejection"]
            .as_str()
            .unwrap()
            .contains("RT_REQUIRE_MODE"));
    }

    // 2. RT_REQUIRE_MODE vs Step::RackReach -> RT_REQUIRE_MODE wins (Priority 5 beats Priority 10)
    {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/ranked-rack-pool");
        let dir = tempfile::tempdir().unwrap();
        fs::copy(fixture.join("design.v"), dir.path().join("design.v")).unwrap();
        let mut specs: Value =
            serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
        let eth200 = json!({"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}});
        for c in specs["components"].as_array_mut().unwrap().iter_mut() {
            let id = c["id"].as_str().unwrap_or("").to_owned();
            if matches!(
                id.as_str(),
                "example.server.v1" | "example.stock-a.v1" | "face.switch.v1"
            ) {
                c["modes"].as_array_mut().unwrap().push(eth200.clone());
                for t in c["terminals"].as_array_mut().unwrap().iter_mut() {
                    if id == "face.switch.v1" && t["id"] == "p0" {
                        t["modes"] = json!(["eth200"]);
                    } else if id == "face.switch.v1" && t["id"] == "p1" {
                        t["modes"] = json!(["eth100"]);
                    } else {
                        t["modes"] = json!(["eth100", "eth200"]);
                    }
                }
            }
        }
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        let base_tcl = fs::read_to_string(fixture.join("constraints.tcl")).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "{base_tcl}\n\
                 set_property RT_REQUIRE_MODE eth100 [get_nets site/client_pin]\n\
                 set_property RT_PREFERRED_MODE {{eth100 eth200}} [get_nets site/client_pin]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        let cands = stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap();
        assert_eq!(cands.len(), 4);
        assert!(cands[0]["rejection"]
            .as_str()
            .unwrap()
            .contains("RT_REQUIRE_MODE"));
        assert!(cands[3]["rejection"]
            .as_str()
            .unwrap()
            .contains("physical reach"));
    }

    // 3. mating::check (Mpo12) + RT_REQUIRE_MODE + 5m<8m in 5-obj and 4-obj ranked_rack_ports -> mating::check wins
    for five_obj in [true, false] {
        let mut specs = r6_caveat2_specs(&["eth200"], &["eth100"]);
        let comps = specs["components"].as_array_mut().unwrap();
        let sw = comps
            .iter_mut()
            .find(|c| c["id"] == "example.sw-iso.v1")
            .unwrap();
        sw["terminals"][0]["connector"] = json!("Mpo12");
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        let (stock_tcl, route_tcl, objectives) = if five_obj {
            (
                format!(
                    "set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                     set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
                ),
                "{b0x b0y b0z}",
                json!([
                    "RT_PREFERRED_PORT",
                    "RT_PREFERRED_MODE",
                    "RT_PREFERRED_RACK_U",
                    "RT_PREFERRED_ROUTE",
                    "RT_PREFERRED_CABLE_STOCK"
                ]),
            )
        } else {
            (
                format!(
                    "set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/c_ra]\n"
                ),
                "{a0x a0y}",
                json!([
                    "RT_PREFERRED_PORT",
                    "RT_PREFERRED_MODE",
                    "RT_PREFERRED_RACK_U"
                ]),
            )
        };
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
                 set_property RT_PREFERRED_MODE {{eth100 eth200}} [get_nets site/sa_out]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{route_tcl}}} [get_cells site/c_ra]\n\
                 {stock_tcl}"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": objectives
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_selected_parity_and_store(&entry, ConstraintMode::Strict);
        assert_eq!(
            stored.producer["resolution"]["selected_ports"][0]["terminal"],
            "pa1"
        );
        let rejection = stored.producer["resolution"]["candidates"][0]["rejection"]
            .as_str()
            .unwrap();
        assert!(
            rejection.contains("connector does not mate cable"),
            "five_obj={five_obj}: expected mating rejection, got: {rejection}"
        );
        assert!(
            !rejection.contains("RT_REQUIRE_MODE") && !rejection.contains("shorter than"),
            "five_obj={five_obj}: lower-priority rejection leaked: {rejection}"
        );
    }

    // 4. 5m<8m + Optical exceeded (Strict, 5-obj) -> 5m<8m wins (Priority 9 beats Priority 13)
    {
        let mut specs = r6_caveat2_specs(&["eth100"], &["eth100"]);
        let comps = specs["components"].as_array_mut().unwrap();
        let modes_both = json!([
            {
                "id":"eth100","protocol":"ethernet",
                "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                "max_channel_insertion_loss":{"value":{"literal":100},"unit":"millidecibels"}
            },
            {
                "id":"eth200","protocol":"ethernet",
                "rate_bps":{"literal":200000000000u64},"lanes":{"literal":1},
                "max_channel_insertion_loss":{"value":{"literal":50000},"unit":"millidecibels"}
            }
        ]);
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" || c["id"] == "example.sw-iso.v1" {
                c["source"]["title"] = json!("Configured fixture");
                c["modes"] = modes_both.clone();
                if c["id"] == "example.sw-iso.v1" {
                    c["terminals"][1]["modes"] = json!(["eth100"]);
                    c["terminals"][2]["modes"] = json!(["eth100", "eth200"]);
                } else {
                    c["terminals"][0]["modes"] = json!(["eth100", "eth200"]);
                }
            }
            if c["id"] == STOCK_A {
                c["source"]["title"] = json!("Configured fixture cable");
                c["modes"] = json!([{"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}}]);
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(|t| t["modes"] = json!(["eth100"]));
                c["cable"]["attenuation"] =
                    json!({"value":{"literal":500000},"unit":"millidecibels_per_kilometer"});
            }
            if c["id"] == STOCK_B {
                c["source"]["title"] = json!("Configured fixture cable");
                c["modes"] = json!([{"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}]);
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(|t| t["modes"] = json!(["eth200"]));
                c["cable"]["attenuation"] =
                    json!({"value":{"literal":500000},"unit":"millidecibels_per_kilometer"});
            }
        }
        let mut cable_ok = comps.iter().find(|c| c["id"] == STOCK_B).unwrap().clone();
        cable_ok["id"] = json!("example.cable-ok.v1");
        cable_ok["modes"] = json!([{"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}}]);
        cable_ok["terminals"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .for_each(|t| t["modes"] = json!(["eth100"]));
        cable_ok["cable"]["attenuation"] =
            json!({"value":{"literal":1},"unit":"millidecibels_per_kilometer"});
        comps.push(cable_ok);
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r6_caveat2_base_hdl().replace("example.stock-a.v1", "example.cable-ok.v1"),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_PREFERRED_MODE {{eth100 eth200}} [get_nets site/sa_out]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": [
                    "RT_PREFERRED_PORT",
                    "RT_PREFERRED_MODE",
                    "RT_PREFERRED_RACK_U",
                    "RT_PREFERRED_ROUTE",
                    "RT_PREFERRED_CABLE_STOCK"
                ]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert!(stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| {
                c["feasible"] == false
                    && c["routes"][0]["segments"] == json!(["b0x", "b0y", "b0z"])
                    && c["rejection"]
                        .as_str()
                        .unwrap()
                        .contains("shorter than assigned route")
            }));
    }
}

#[test]
fn bug_c_nic_inside_computer_differing_modes_export_agreement_and_safety() {
    use fabric_model::optical::ConstraintMode;

    let nic_specs = |n0_modes: Value,
                     n1_modes: Value,
                     n0_conn: &str,
                     u_conn: Option<&str>,
                     extra_mode: bool| {
        let mut specs = r6_caveat2_specs(&["eth100"], &["eth100"]);
        let comps = specs["components"].as_array_mut().unwrap();
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" {
                c["source"]["title"] = json!("Configured server");
                c["modes"] = json!([
                    {
                        "id":"eth100","protocol":"ethernet",
                        "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                        "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
                    },
                    {
                        "id":"eth200","protocol":"ethernet",
                        "rate_bps":{"literal":200000000000u64},"lanes":{"literal":1},
                        "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
                    }
                ]);
            }
            if c["id"] == STOCK_A || c["id"] == STOCK_B {
                c["source"]["title"] = json!("Configured cable");
                c["cable"]["attenuation"] = json!({
                    "value":{"literal":500000},"unit":"millidecibels_per_kilometer"
                });
            }
        }
        let mut nic = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        nic["id"] = json!("example.nic-pool.v1");
        nic["kind"] = json!("nic_controller");
        let mut nic_modes = vec![
            json!({
                "id":"eth100_low","protocol":"ethernet",
                "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}
            }),
            json!({
                "id":"eth100","protocol":"ethernet",
                "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
            }),
        ];
        if extra_mode {
            nic_modes.push(json!({
                "id":"eth200","protocol":"ethernet",
                "rate_bps":{"literal":200000000000u64},"lanes":{"literal":1},
                "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
            }));
        }
        nic["modes"] = json!(nic_modes);
        nic["interfaces"] = json!({
            "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["n0","n1"]}}
        });
        nic["terminals"] = json!([
            {"id":"n0","logical_index":0,"modes":n0_modes,"connector":n0_conn},
            {"id":"n1","logical_index":1,"modes":n1_modes,"connector":"LcDuplex"}
        ]);
        nic.as_object_mut().unwrap().remove("facts");
        comps.push(nic);

        let mut host = comps
            .iter()
            .find(|c| c["id"] == "example.server.v1")
            .unwrap()
            .clone();
        host["id"] = json!("example.host-wrap.v1");
        host["modes"] = json!([host["modes"][0].clone()]);
        host["interfaces"] = json!({
            "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["u_exp"]}}
        });
        let mut u_term = json!({
            "id":"u_exp","logical_index":0,"modes":["eth100"],
            "export":{"instance":["nic"],"interface":"uplink","bit":0}
        });
        if let Some(conn) = u_conn {
            u_term["connector"] = json!(conn);
        }
        host["terminals"] = json!([u_term]);
        comps.push(host);

        let mut sw = comps
            .iter()
            .find(|c| c["id"] == "example.sw-iso.v1")
            .unwrap()
            .clone();
        sw["id"] = json!("example.sw-fixed.v1");
        sw["interfaces"] = json!({
            "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_in"]}},
            "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}}
        });
        sw["terminals"] = json!([
            {"id":"pa_in","logical_index":0,"modes":["eth100","eth200"],"connector":"LcDuplex"},
            {"id":"pa_out","logical_index":1,"modes":["eth100","eth200"],"connector":"LcDuplex"}
        ]);
        comps.push(sw);
        specs
    };

    // 1. 1-level & 2-level differing modes (n0=eth100_low vs n1=eth100, and n0=[eth100,eth200] vs n1=[eth100])
    //    WITHOUT RT_PREFERRED_PORT Tcl clause and WITH it, with and without stock search, Strict & Warn.
    for two_level in [false, true] {
        for with_port_tcl in [false, true] {
            for with_stock in [false, true] {
                for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
                    let mut specs = nic_specs(
                        json!(["eth100_low"]),
                        json!(["eth100"]),
                        "LcDuplex",
                        Some("LcDuplex"),
                        false,
                    );
                    if two_level {
                        for c in specs["components"].as_array_mut().unwrap() {
                            if c["id"] == "example.host-wrap.v1" {
                                c["terminals"][0]["export"]["instance"] = json!(["riser", "nic"]);
                            }
                        }
                    }
                    let hdl = if two_level {
                        r#"
(* blackbox, rt_spec = "example.nic-pool.v1" *) module nic_ctrl(inout wire uplink); endmodule
module riser_mod(inout wire uplink);
  nic_ctrl nic(.uplink(uplink));
endmodule
(* rt_spec = "example.host-wrap.v1" *) module host_wrap(inout wire uplink);
  riser_mod riser(.uplink(uplink));
endmodule
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-fixed.v1" *) module sw_fixed(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire ha, sa, sa_out, ra;
  host_wrap h0(.uplink(ha));
  sw_fixed sw_a(.p_a(sa), .p_a_out(sa_out));
  server r1(.uplink(ra));
  cable_a c_la(.a(ha), .b(sa));
  link_req c_ra(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#
                    } else {
                        r#"
(* blackbox, rt_spec = "example.nic-pool.v1" *) module nic_ctrl(inout wire uplink); endmodule
(* rt_spec = "example.host-wrap.v1" *) module host_wrap(inout wire uplink);
  nic_ctrl nic(.uplink(uplink));
endmodule
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-fixed.v1" *) module sw_fixed(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire ha, sa, sa_out, ra;
  host_wrap h0(.uplink(ha));
  sw_fixed sw_a(.p_a(sa), .p_a_out(sa_out));
  server r1(.uplink(ra));
  cable_a c_la(.a(ha), .b(sa));
  link_req c_ra(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#
                    };
                    let dir = tempfile::tempdir().unwrap();
                    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
                    fs::write(dir.path().join("design.v"), hdl).unwrap();
                    let pin_path = if two_level {
                        "site/h0/riser/nic/uplink"
                    } else {
                        "site/h0/nic/uplink"
                    };
                    let port_tcl = if with_port_tcl {
                        format!("set_property RT_PREFERRED_PORT {{n1 n0}} [get_pins {pin_path}]\n")
                    } else {
                        String::new()
                    };
                    let stock_tcl = if with_stock {
                        format!(
                            "set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                             set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
                        )
                    } else {
                        format!(
                            "set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/c_ra]\n"
                        )
                    };
                    fs::write(
                        dir.path().join("constraints.tcl"),
                        format!(
                            "{port_tcl}\
                             set_property RT_PREFERRED_MODE {{eth100}} [get_nets site/sa_out]\n\
                             {stock_tcl}"
                        ),
                    )
                    .unwrap();
                    let objectives = if with_stock {
                        json!([
                            "RT_PREFERRED_MODE",
                            "RT_PREFERRED_PORT",
                            "RT_PREFERRED_CABLE_STOCK"
                        ])
                    } else {
                        json!(["RT_PREFERRED_MODE", "RT_PREFERRED_PORT"])
                    };
                    let entry = dir.path().join("design.json");
                    fs::write(
                        &entry,
                        json!({
                            "format":"computwin.design.v1","top":"design","sources":["design.v"],
                            "specifications":["devices.json"],"constraints":["constraints.tcl"],
                            "objectives": objectives
                        })
                        .to_string(),
                    )
                    .unwrap();
                    let stored = verify_coupled_parity_returning(&entry, mode);
                    let expected_terminal = if with_port_tcl { "n1" } else { "n0" };
                    assert_eq!(
                        stored.producer["resolution"]["selected_ports"][0]["terminal"],
                        expected_terminal
                    );
                }
            }
        }
    }

    // 2. Export agreement abort parity (`Flat` vs `Terms`): incompatible mode and disagreeing connector
    for bad_connector in [false, true] {
        let specs = if bad_connector {
            nic_specs(
                json!(["eth100"]),
                json!(["eth100"]),
                "Mpo12",
                Some("LcDuplex"),
                false,
            )
        } else {
            nic_specs(
                json!(["eth200"]),
                json!(["eth100"]),
                "LcDuplex",
                Some("LcDuplex"),
                true,
            )
        };
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.nic-pool.v1" *) module nic_ctrl(inout wire uplink); endmodule
(* rt_spec = "example.host-wrap.v1" *) module host_wrap(inout wire uplink);
  nic_ctrl nic(.uplink(uplink));
endmodule
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-fixed.v1" *) module sw_fixed(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire ha, sa, sa_out;
  host_wrap h0(.uplink(ha));
  sw_fixed sw_a(.p_a(sa), .p_a_out(sa_out));
  cable_a c_la(.a(ha), .b(sa));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(dir.path().join("constraints.tcl"), "").unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT"]
            })
            .to_string(),
        )
        .unwrap();
        let out = tempfile::tempdir().unwrap();
        let terms_err = physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
            .err()
            .unwrap();
        assert!(
            !fabric_engine::build::uncomposed::is_uncomposed(&terms_err),
            "unexpected uncomposed refusal: {terms_err:#}"
        );
        let expected_sub = if bad_connector {
            "connector LcDuplex disagrees with"
        } else {
            "export site/h0/u_exp has incompatible protocol mode"
        };
        assert!(
            format!("{terms_err:#}").contains(expected_sub),
            "terms: {terms_err:#}"
        );
    }
}

#[test]
fn iter9_finding1_4obj_port_rack_route_stock_with_require_mode() {
    use fabric_model::optical::ConstraintMode;

    // 1. 4-obj [Port, Rack, Route, Stock] + RT_REQUIRE_MODE on port-pool net `site/sa` (16 == 16).
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth200"], &["eth100"]).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 5}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{5 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": [
                    "RT_PREFERRED_PORT",
                    "RT_PREFERRED_RACK_U",
                    "RT_PREFERRED_ROUTE",
                    "RT_PREFERRED_CABLE_STOCK"
                ]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        let cands = stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap();
        assert_eq!(cands.len(), 16);
        for (idx, cand) in cands[..8].iter().enumerate() {
            assert_eq!(cand["feasible"], false, "cand {idx}");
            assert!(
                !cand["placements"].as_array().unwrap().is_empty(),
                "cand {idx}"
            );
            assert!(!cand["routes"].as_array().unwrap().is_empty(), "cand {idx}");
            assert!(
                cand["rejection"]
                    .as_str()
                    .unwrap()
                    .contains("RT_REQUIRE_MODE"),
                "cand {idx}: {:?}",
                cand["rejection"]
            );
        }
    }

    // 2. Non-pool 1-mode link_request stocks (`STOCK_A` `[eth100]` vs `STOCK_B` `[eth200]`) + RT_REQUIRE_MODE eth100 [get_nets site/sa_out] + RackU overlap -> Priority 5 beats Priority 7.
    {
        let mut specs = r6_caveat2_specs(&["eth100"], &["eth100"]);
        let comps = specs["components"].as_array_mut().unwrap();
        for c in comps.iter_mut() {
            if c["id"] == STOCK_B {
                c["modes"] = json!([{
                    "id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}
                }]);
                for t in c["terminals"].as_array_mut().unwrap().iter_mut() {
                    t["modes"] = json!(["eth200"]);
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa_out]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{5 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{5 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": [
                    "RT_PREFERRED_PORT",
                    "RT_PREFERRED_RACK_U",
                    "RT_PREFERRED_ROUTE",
                    "RT_PREFERRED_CABLE_STOCK"
                ]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        let cands = stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap();
        assert_eq!(cands.len(), 16);
        assert!(cands[1]["rejection"]
            .as_str()
            .unwrap()
            .contains("RT_REQUIRE_MODE"));
    }
}

#[test]
fn iter9_finding4_5obj_differing_stock_attenuation_and_source_title() {
    use fabric_model::optical::ConstraintMode;

    for diff_source_title in [false, true] {
        let mut specs = r6_caveat2_specs(&["eth200"], &["eth100"]);
        let comps = specs["components"].as_array_mut().unwrap();
        for c in comps.iter_mut() {
            if c["id"] == STOCK_B {
                if diff_source_title {
                    c["source"]["title"] = json!("Configured different vendor source title");
                } else {
                    c["source"]["title"] = json!("Configured illustrative cable");
                    c["cable"]["attenuation"] =
                        json!({"value":{"literal":500},"unit":"millidecibels_per_kilometer"});
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
                 set_property RT_PREFERRED_MODE {{eth100 eth200}} [get_nets site/sa_out]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 5}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{5 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": [
                    "RT_PREFERRED_PORT",
                    "RT_PREFERRED_MODE",
                    "RT_PREFERRED_RACK_U",
                    "RT_PREFERRED_ROUTE",
                    "RT_PREFERRED_CABLE_STOCK"
                ]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert!(stored.producer.contains_key("stock_alternative_bindings"));
        assert!(!stored.producer.contains_key("ranked_stock_mode_bindings"));
    }

    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            r6_caveat2_specs(&["eth200"], &["eth100"]).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
                 set_property RT_PREFERRED_MODE {{eth100 eth200}} [get_nets site/sa_out]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 5}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{5 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": [
                    "RT_PREFERRED_PORT",
                    "RT_PREFERRED_MODE",
                    "RT_PREFERRED_RACK_U",
                    "RT_PREFERRED_ROUTE",
                    "RT_PREFERRED_CABLE_STOCK"
                ]
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        assert!(stored.producer.contains_key("ranked_stock_mode_bindings"));
    }
}

#[test]
fn iter9_cross_axis_non_winner_tamper_vectors_v1_to_v12() {
    use fabric_model::optical::ConstraintMode;

    let cases: Vec<(&str, Value, String, bool)> = vec![
        (
            "1obj_Rack_with_ports",
            json!(["RT_PREFERRED_RACK_U"]),
            format!(
                "set_property RT_PHYSICAL_PORT pa1 [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 2}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{2 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/c_ra]\n"
            ),
            false,
        ),
        (
            "1obj_Rack_no_ports",
            json!(["RT_PREFERRED_RACK_U"]),
            format!(
                "set_property RT_ALLOWED_RACK_U {{1 2}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{2 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/c_ra]\n"
            ),
            false,
        ),
        (
            "2obj_Stock_Rack",
            json!(["RT_PREFERRED_CABLE_STOCK", "RT_PREFERRED_RACK_U"]),
            format!(
                "set_property RT_PHYSICAL_PORT pa1 [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 2}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{2 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_B} {STOCK_A}}} [get_cells site/c_ra]\n"
            ),
            false,
        ),
        (
            "2obj_Port_Rack",
            json!(["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U"]),
            format!(
                "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 2}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{2 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/c_ra]\n"
            ),
            false,
        ),
        (
            "3obj_Port_Rack_Route",
            json!(["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE"]),
            format!(
                "set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 2}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{2 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A}}} [get_cells site/c_ra]\n"
            ),
            false,
        ),
        (
            "4obj_Port_Rack_Route_Stock_require_mode",
            json!(["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]),
            format!(
                "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 5}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{5 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
            false,
        ),
        (
            "5obj_differing_attenuation",
            json!(["RT_PREFERRED_PORT", "RT_PREFERRED_MODE", "RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]),
            format!(
                "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
                 set_property RT_PREFERRED_MODE {{eth100 eth200}} [get_nets site/sa_out]\n\
                 set_property RT_PREFERRED_PORT {{pa0 pa1}} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 5}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{5 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {{{STOCK_A} {STOCK_B}}} [get_cells site/c_ra]\n"
            ),
            true,
        ),
    ];

    for (label, objectives, tcl, diff_atten) in cases {
        let mut specs = r6_caveat2_specs(&["eth200"], &["eth100"]);
        if diff_atten {
            for c in specs["components"].as_array_mut().unwrap().iter_mut() {
                if c["id"] == STOCK_B {
                    c["source"]["title"] = json!("Configured illustrative cable");
                    c["cable"]["attenuation"] =
                        json!({"value":{"literal":500},"unit":"millidecibels_per_kilometer"});
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(dir.path().join("design.v"), r6_caveat2_base_hdl()).unwrap();
        fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": objectives
            })
            .to_string(),
        )
        .unwrap();
        let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
        let cands = stored.producer["resolution"]["candidates"]
            .as_array()
            .unwrap();
        let winner_ranks =
            cands.iter().find(|c| c["feasible"] == true).unwrap()["objective_ranks"].clone();
        assert!(
            cands
                .iter()
                .any(|c| c["feasible"] == true && c["objective_ranks"] != winner_ranks),
            "{label}: missing feasible non-winner"
        );
    }
}

#[test]
fn iter14_mixed_scoped_and_root_link_request_parity_verify_and_tamper() {
    use fabric_model::optical::ConstraintMode;

    let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
    let mode100 = json!({
        "id": "eth100", "generation": 1, "protocol": "ethernet",
        "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}
    });
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {"id":"fx.site.v1","revision":"1","kind":"datacenter","source":source,"modes":[]},
            {"id":"fx.srv.v1","revision":"1","kind":"computer","source":source,"modes":[mode100.clone()],
             "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]}]},
            {"id":"fx.req.v1","revision":"1","kind":"link_request","source":source,"modes":[],
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","modes":[]},
                          {"id":"b","modes":[]}]},
            {"id":"fx.cab_fast.v1","revision":"1","kind":"cable","source":source,"modes":[mode100.clone()],
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                          {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}}},
            {"id":"fx.cab_alt.v1","revision":"1","kind":"cable","source":source,"modes":[mode100],
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                          {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":2000},"unit":"millimeters"}}}
        ]
    });
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        dir.path().join("design.v"),
        r#"(* blackbox, rt_spec = "fx.srv.v1" *) module srv(inout wire p); endmodule
(* blackbox, rt_spec = "fx.req.v1" *) module link_req(inout wire a, b); endmodule
module pair_mod(inout wire ext);
  wire l, r;
  srv s_left(.p(l));
  srv s_right(.p(r));
  link_req req(.a(l), .b(r));
  srv s_ext(.p(ext));
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  wire w0, w1;
  pair_mod p0(.ext(w0));
  pair_mod p1(.ext(w1));
  link_req core_link(.a(w0), .b(w1));
endmodule
module design; site_mod site(); endmodule
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        "current_block pair_mod {\n\
           set_property RT_ALLOWED_CABLE_STOCK {fx.cab_fast.v1 fx.cab_alt.v1} [get_cells req]\n\
           set_property RT_PREFERRED_CABLE_STOCK {fx.cab_alt.v1 fx.cab_fast.v1} [get_cells req]\n\
         }\n\
         set_property RT_ALLOWED_CABLE_STOCK {fx.cab_alt.v1} [get_cells site/core_link]\n",
    )
    .unwrap();
    let entry = dir.path().join("design.json");
    fs::write(
        &entry,
        json!({
            "format":"computwin.design.v1","top":"design","sources":["design.v"],
            "specifications":["devices.json"],"constraints":["constraints.tcl"],
            "objectives":["RT_PREFERRED_CABLE_STOCK"]
        })
        .to_string(),
    )
    .unwrap();

    let stored = verify_coupled_parity_returning(&entry, ConstraintMode::Strict);
    assert!(stored.producer.contains_key("stock_alternative_bindings"));
    let cands = stored.producer["resolution"]["candidates"]
        .as_array()
        .unwrap();
    assert_eq!(cands.len(), 4);
    assert_eq!(cands[0]["objective_ranks"], json!([[0, 0]]));
}
