use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprCall, File, ItemFn, Local, Pat, Stmt, UseTree};

const LOWERING_CALL: &str = "lower_fabric_to_graph";
const CARDINALITY_CALL: &str = "graph_lowering_cardinality";
const EXACT_BUILDER_CALL: &str = "new_with_exact_lowering_capacity";
const CABLE_ONLY_BUILDER_CALL: &str = "new_with_exact_cable_capacity";

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("fabric-engine must live under <workspace>/crates")
        .to_path_buf()
}

fn rust_sources_under(directory: &Path) -> Vec<PathBuf> {
    let mut sources = Vec::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(directory).expect("read producer source directory") {
            let path = entry.expect("read producer source entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().and_then(|extension| extension.to_str()) == Some("rs") {
                sources.push(path);
            }
        }
    }
    sources
}

fn canonical_call_name(call: &ExprCall, aliases: &HashMap<String, String>) -> Option<String> {
    fn path_name(expression: &Expr) -> Option<String> {
        match expression {
            Expr::Path(path) => path
                .path
                .segments
                .last()
                .map(|segment| segment.ident.to_string()),
            Expr::Group(group) => path_name(&group.expr),
            Expr::Paren(paren) => path_name(&paren.expr),
            _ => None,
        }
    }

    let name = path_name(&call.func)?;
    Some(aliases.get(&name).cloned().unwrap_or(name))
}

struct CallCollector<'ast, 'aliases> {
    aliases: &'aliases HashMap<String, String>,
    calls: Vec<(String, &'ast ExprCall)>,
}

impl<'ast, 'aliases> Visit<'ast> for CallCollector<'ast, 'aliases> {
    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if let Some(name) = canonical_call_name(call, self.aliases) {
            self.calls.push((name, call));
        }
        visit::visit_expr_call(self, call);
    }
}

fn calls_in_expr<'ast>(
    expression: &'ast Expr,
    aliases: &HashMap<String, String>,
) -> Vec<(String, &'ast ExprCall)> {
    let mut collector = CallCollector {
        aliases,
        calls: Vec::new(),
    };
    collector.visit_expr(expression);
    collector.calls
}

fn calls_in_block<'ast>(
    block: &'ast Block,
    aliases: &HashMap<String, String>,
) -> Vec<(String, &'ast ExprCall)> {
    let mut collector = CallCollector {
        aliases,
        calls: Vec::new(),
    };
    collector.visit_block(block);
    collector.calls
}

struct ShallowCallCollector<'ast, 'aliases> {
    aliases: &'aliases HashMap<String, String>,
    calls: Vec<(String, &'ast ExprCall)>,
}

impl<'ast, 'aliases> Visit<'ast> for ShallowCallCollector<'ast, 'aliases> {
    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if let Some(name) = canonical_call_name(call, self.aliases) {
            self.calls.push((name, call));
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_block(&mut self, _block: &'ast Block) {}

    fn visit_item_fn(&mut self, _function: &'ast ItemFn) {}

    fn visit_impl_item_fn(&mut self, _function: &'ast syn::ImplItemFn) {}
}

fn shallow_calls_in_stmt<'ast>(
    statement: &'ast Stmt,
    aliases: &HashMap<String, String>,
) -> Vec<(String, &'ast ExprCall)> {
    let mut collector = ShallowCallCollector {
        aliases,
        calls: Vec::new(),
    };
    collector.visit_stmt(statement);
    collector.calls
}

#[derive(Default)]
struct PathCollector {
    names: HashSet<String>,
}

impl<'ast> Visit<'ast> for PathCollector {
    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        if path.qself.is_none() && path.path.segments.len() == 1 {
            if let Some(segment) = path.path.segments.last() {
                self.names.insert(segment.ident.to_string());
            }
        }
        visit::visit_expr_path(self, path);
    }
}

fn referenced_names(expression: &Expr) -> HashSet<String> {
    let mut collector = PathCollector::default();
    collector.visit_expr(expression);
    collector.names
}

#[derive(Default)]
struct PatCollector {
    names: Vec<String>,
}

impl<'ast> Visit<'ast> for PatCollector {
    fn visit_pat_ident(&mut self, pattern: &'ast syn::PatIdent) {
        self.names.push(pattern.ident.to_string());
        visit::visit_pat_ident(self, pattern);
    }
}

fn bound_names(pattern: &Pat) -> Vec<String> {
    let mut collector = PatCollector::default();
    collector.visit_pat(pattern);
    collector.names
}

fn collect_use_aliases(tree: &UseTree, aliases: &mut HashMap<String, String>) {
    match tree {
        UseTree::Rename(rename) => {
            let original = rename.ident.to_string();
            if [
                LOWERING_CALL,
                CARDINALITY_CALL,
                EXACT_BUILDER_CALL,
                CABLE_ONLY_BUILDER_CALL,
            ]
            .contains(&original.as_str())
            {
                aliases.insert(rename.rename.to_string(), original);
            }
        }
        UseTree::Group(group) => {
            for item in &group.items {
                collect_use_aliases(item, aliases);
            }
        }
        UseTree::Path(path) => collect_use_aliases(&path.tree, aliases),
        UseTree::Glob(_) | UseTree::Name(_) => {}
    }
}

#[derive(Default)]
struct SourceInventory<'ast> {
    aliases: HashMap<String, String>,
    functions: Vec<(String, &'ast syn::Signature, &'ast Block)>,
    free_functions: HashMap<String, Vec<&'ast ItemFn>>,
}

impl<'ast> Visit<'ast> for SourceInventory<'ast> {
    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        collect_use_aliases(&item.tree, &mut self.aliases);
        visit::visit_item_use(self, item);
    }

    fn visit_item_fn(&mut self, function: &'ast ItemFn) {
        let name = function.sig.ident.to_string();
        self.functions
            .push((name.clone(), &function.sig, &function.block));
        self.free_functions.entry(name).or_default().push(function);
        visit::visit_block(self, &function.block);
    }

    fn visit_impl_item_fn(&mut self, function: &'ast syn::ImplItemFn) {
        self.functions.push((
            format!("impl::{}", function.sig.ident),
            &function.sig,
            &function.block,
        ));
        visit::visit_block(self, &function.block);
    }
}

#[derive(Clone, Default)]
struct ValueBindings {
    values: HashMap<String, usize>,
    parameter_indexes: HashMap<usize, usize>,
    next_value: usize,
}

impl ValueBindings {
    fn from_signature(signature: &syn::Signature) -> Self {
        let mut values = Self::default();
        for (index, argument) in signature.inputs.iter().enumerate() {
            match argument {
                syn::FnArg::Receiver(_) => values.bind_names(["self".to_string()], Some(index)),
                syn::FnArg::Typed(argument) => {
                    values.bind_names(bound_names(&argument.pat), Some(index));
                }
            }
        }
        values
    }

    fn bind_names(&mut self, names: impl IntoIterator<Item = String>, parameter: Option<usize>) {
        for name in names {
            let value = self.next_value;
            self.next_value += 1;
            self.values.insert(name, value);
            if let Some(parameter) = parameter {
                self.parameter_indexes.insert(value, parameter);
            }
        }
    }

    fn bind_local(&mut self, local: &Local) {
        self.bind_names(bound_names(&local.pat), None);
    }

    fn resolve(&self, expression: &Expr) -> Option<usize> {
        let name = builder_argument(expression)?;
        self.values.get(&name).copied()
    }
}

#[derive(Clone, Default)]
struct DerivedBindings {
    origins: HashMap<String, usize>,
    origin_sources: HashMap<usize, usize>,
    next_origin: usize,
}

impl DerivedBindings {
    fn origin_ids_in(&self, expression: &Expr) -> HashSet<usize> {
        referenced_names(expression)
            .into_iter()
            .filter_map(|name| self.origins.get(&name).copied())
            .collect()
    }

    fn record_local(
        &mut self,
        local: &Local,
        values: &ValueBindings,
        aliases: &HashMap<String, String>,
    ) {
        let names = bound_names(&local.pat);
        for name in &names {
            self.origins.remove(name);
        }
        let Some(initializer) = &local.init else {
            return;
        };
        let calls = calls_in_expr(&initializer.expr, aliases);
        let providers: Vec<_> = calls
            .iter()
            .filter(|(name, _)| name == CARDINALITY_CALL)
            .map(|(_, call)| *call)
            .collect();

        let origin = if providers.len() == 1 {
            let origin = self.next_origin;
            self.next_origin += 1;
            if let Some(source) = providers[0]
                .args
                .first()
                .and_then(|fabric| values.resolve(fabric))
            {
                self.origin_sources.insert(origin, source);
            }
            Some(origin)
        } else if providers.is_empty() {
            let origins = self.origin_ids_in(&initializer.expr);
            (origins.len() == 1).then(|| *origins.iter().next().expect("one origin"))
        } else {
            None
        };

        if let Some(origin) = origin {
            for name in names {
                self.origins.insert(name, origin);
            }
        }
    }

    fn source_for(&self, origin: usize) -> Option<usize> {
        self.origin_sources.get(&origin).copied()
    }
}

fn tail_expression(block: &Block) -> Option<&Expr> {
    match block.stmts.last() {
        Some(Stmt::Expr(expression, None)) => Some(expression),
        _ => None,
    }
}

fn derived_bindings(
    function: &ItemFn,
    aliases: &HashMap<String, String>,
) -> (DerivedBindings, ValueBindings) {
    let mut derived = DerivedBindings::default();
    let mut values = ValueBindings::from_signature(&function.sig);
    for statement in &function.block.stmts {
        if let Stmt::Local(local) = statement {
            derived.record_local(local, &values, aliases);
            values.bind_local(local);
        }
    }
    (derived, values)
}

#[derive(Clone, Copy)]
struct ExactBuilderHelper {
    fabric_argument: usize,
}

fn cardinality_origin(
    metadata: &Expr,
    num_cables: &Expr,
    derived: &DerivedBindings,
) -> Option<usize> {
    let metadata_origins = derived.origin_ids_in(metadata);
    let cable_origins = derived.origin_ids_in(num_cables);
    if metadata_origins.len() != 1 || metadata_origins != cable_origins {
        return None;
    }
    metadata_origins.into_iter().next()
}

fn exact_constructor_origin(constructor: &ExprCall, derived: &DerivedBindings) -> Option<usize> {
    cardinality_origin(
        constructor.args.iter().nth(1)?,
        constructor.args.iter().nth(2)?,
        derived,
    )
}

fn is_scratch_planner_constructor(call: &ExprCall) -> bool {
    fn exact_path(expression: &Expr) -> bool {
        match expression {
            Expr::Path(path) if path.qself.is_none() => {
                if path
                    .path
                    .segments
                    .iter()
                    .any(|segment| !matches!(segment.arguments, syn::PathArguments::None))
                {
                    return false;
                }
                let segments: Vec<_> = path
                    .path
                    .segments
                    .iter()
                    .map(|segment| segment.ident.to_string())
                    .collect();
                matches!(
                    segments
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .as_slice(),
                    ["GraphScratchPlanner", "new"]
                        | ["GraphScratchPlanner", "new_with_optional_budget"]
                        | ["fabric_graph", "builder", "GraphScratchPlanner", "new"]
                        | [
                            "fabric_graph",
                            "builder",
                            "GraphScratchPlanner",
                            "new_with_optional_budget"
                        ]
                )
            }
            Expr::Group(group) => exact_path(&group.expr),
            Expr::Paren(paren) => exact_path(&paren.expr),
            _ => false,
        }
    }
    exact_path(&call.func)
}

fn classify_helpers(inventory: &SourceInventory<'_>) -> HashMap<String, ExactBuilderHelper> {
    let mut helpers = HashMap::new();

    // A shared builder helper is accepted only when the returned exact
    // constructor consumes metadata and cable counts from one cardinality
    // origin, and that origin is one of the helper's explicit arguments.
    for (name, definitions) in &inventory.free_functions {
        if definitions.len() != 1 {
            continue;
        }
        let function = definitions[0];
        let block = &function.block;
        let calls = calls_in_block(block, &inventory.aliases);
        if calls
            .iter()
            .filter(|(call, _)| call == CARDINALITY_CALL)
            .count()
            != 1
            || calls
                .iter()
                .any(|(call, _)| call == LOWERING_CALL || call == CABLE_ONLY_BUILDER_CALL)
            || calls
                .iter()
                .filter(|(call, _)| call == EXACT_BUILDER_CALL)
                .count()
                != 1
        {
            continue;
        }
        let Some(tail) = tail_expression(block) else {
            continue;
        };
        let tail_calls = calls_in_expr(tail, &inventory.aliases);
        let Some((_, constructor)) = tail_calls
            .iter()
            .find(|(call, _)| call == EXACT_BUILDER_CALL)
        else {
            continue;
        };
        let (derived, values) = derived_bindings(function, &inventory.aliases);
        let Some(origin) = exact_constructor_origin(constructor, &derived) else {
            continue;
        };
        let Some(source) = derived.source_for(origin) else {
            continue;
        };
        let Some(fabric_argument) = values.parameter_indexes.get(&source).copied() else {
            continue;
        };
        helpers.insert(name.clone(), ExactBuilderHelper { fabric_argument });
    }

    helpers
}

#[derive(Clone, Copy)]
enum BuilderPlan {
    Exact { fabric_value: usize },
    Invalid(&'static str),
}

fn builder_plan(
    initializer: &Expr,
    derived: &DerivedBindings,
    values: &ValueBindings,
    helpers: &HashMap<String, ExactBuilderHelper>,
    aliases: &HashMap<String, String>,
) -> Option<BuilderPlan> {
    let calls = calls_in_expr(initializer, aliases);
    if calls
        .iter()
        .any(|(call, _)| call == CABLE_ONLY_BUILDER_CALL)
    {
        return Some(BuilderPlan::Invalid(
            "builder preserves only exact cable capacity",
        ));
    }

    let exact_helpers: Vec<_> = calls
        .iter()
        .filter_map(|(call, expression)| helpers.get(call).map(|helper| (*helper, *expression)))
        .collect();
    let exact_constructors: Vec<_> = calls
        .iter()
        .filter_map(|(name, call)| {
            if name == EXACT_BUILDER_CALL {
                Some((*call, false))
            } else if is_scratch_planner_constructor(call) {
                Some((*call, true))
            } else {
                None
            }
        })
        .collect();
    if exact_helpers.len() == 1 && exact_constructors.is_empty() {
        let (helper, call) = exact_helpers[0];
        let fabric_value = call
            .args
            .iter()
            .nth(helper.fabric_argument)
            .and_then(|fabric| values.resolve(fabric));
        return Some(match fabric_value {
            Some(fabric_value) => BuilderPlan::Exact { fabric_value },
            None => {
                BuilderPlan::Invalid("shared exact builder is detached from its fabric argument")
            }
        });
    }
    if !exact_helpers.is_empty() || exact_constructors.len() != 1 {
        return (!exact_helpers.is_empty() || !exact_constructors.is_empty()).then_some(
            BuilderPlan::Invalid("builder has an ambiguous exact-capacity provenance"),
        );
    }

    let (constructor, scratch_planner) = exact_constructors[0];
    let origin = if scratch_planner {
        // This file-free sink takes the same exact metadata/cable contract as
        // GraphBuilder, followed by its checked scratch-byte ceiling.
        if constructor.args.len() != 3 {
            return Some(BuilderPlan::Invalid(
                "scratch planner requires exactly three arguments",
            ));
        }
        cardinality_origin(&constructor.args[0], &constructor.args[1], derived)
    } else {
        exact_constructor_origin(constructor, derived)
    };
    let Some(origin) = origin else {
        return Some(BuilderPlan::Invalid(
            "exact builder metadata and cable count do not share one cardinality origin",
        ));
    };
    Some(match derived.source_for(origin) {
        Some(fabric_value) => BuilderPlan::Exact { fabric_value },
        None => {
            BuilderPlan::Invalid("exact builder cardinality is detached from a named fabric value")
        }
    })
}

fn builder_argument(expression: &Expr) -> Option<String> {
    match expression {
        Expr::Path(path) if path.qself.is_none() && path.path.segments.len() == 1 => path
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string()),
        Expr::Reference(reference) => builder_argument(&reference.expr),
        Expr::Group(group) => builder_argument(&group.expr),
        Expr::Paren(paren) => builder_argument(&paren.expr),
        _ => None,
    }
}

fn validate_function(
    function: &str,
    signature: &syn::Signature,
    block: &Block,
    helpers: &HashMap<String, ExactBuilderHelper>,
    aliases: &HashMap<String, String>,
) -> Result<(), String> {
    #[derive(Clone, Copy)]
    struct BuilderBinding {
        plan: BuilderPlan,
        id: usize,
    }

    #[derive(Clone, Default)]
    struct ValidationState {
        derived: DerivedBindings,
        values: ValueBindings,
        builders: HashMap<String, BuilderBinding>,
    }

    struct NestedBlockCollector<'ast> {
        blocks: Vec<&'ast Block>,
    }

    impl<'ast> Visit<'ast> for NestedBlockCollector<'ast> {
        fn visit_block(&mut self, block: &'ast Block) {
            self.blocks.push(block);
        }

        fn visit_item_fn(&mut self, _function: &'ast ItemFn) {}

        fn visit_impl_item_fn(&mut self, _function: &'ast syn::ImplItemFn) {}
    }

    fn validate_block(
        function: &str,
        block: &Block,
        helpers: &HashMap<String, ExactBuilderHelper>,
        aliases: &HashMap<String, String>,
        state: &mut ValidationState,
        next_builder_id: &mut usize,
        consumed: &mut HashSet<usize>,
    ) -> Result<(), String> {
        for statement in &block.stmts {
            for (_, lowering) in shallow_calls_in_stmt(statement, aliases)
                .into_iter()
                .filter(|(call, _)| call == LOWERING_CALL)
            {
                let builder = lowering
                    .args
                    .iter()
                    .nth(2)
                    .and_then(builder_argument)
                    .ok_or_else(|| {
                        format!(
                            "{function}: lowering builder must be a named local exact-plan sink"
                        )
                    })?;
                let binding = state.builders.get(&builder).ok_or_else(|| {
                    format!(
                        "{function}: lowering builder `{builder}` was not constructed in this function"
                    )
                })?;
                match binding.plan {
                    BuilderPlan::Exact { fabric_value } => {
                        let lowering_fabric = lowering
                            .args
                            .first()
                            .and_then(|fabric| state.values.resolve(fabric));
                        if lowering_fabric != Some(fabric_value) {
                            return Err(format!(
                                "{function}: lowering fabric is not the cardinality source for builder `{builder}`"
                            ));
                        }
                    }
                    BuilderPlan::Invalid(reason) => {
                        return Err(format!("{function}: lowering builder `{builder}` {reason}"));
                    }
                }
                if !consumed.insert(binding.id) {
                    return Err(format!(
                        "{function}: exact builder `{builder}` is reused by multiple lowering calls"
                    ));
                }
            }

            let mut nested = NestedBlockCollector { blocks: Vec::new() };
            nested.visit_stmt(statement);
            for nested_block in nested.blocks {
                let mut nested_state = state.clone();
                validate_block(
                    function,
                    nested_block,
                    helpers,
                    aliases,
                    &mut nested_state,
                    next_builder_id,
                    consumed,
                )?;
            }

            if let Stmt::Local(local) = statement {
                if let Some(initializer) = &local.init {
                    if let Some(plan) = builder_plan(
                        &initializer.expr,
                        &state.derived,
                        &state.values,
                        helpers,
                        aliases,
                    ) {
                        let id = *next_builder_id;
                        *next_builder_id += 1;
                        for name in bound_names(&local.pat) {
                            state.builders.insert(name, BuilderBinding { plan, id });
                        }
                    }
                }
                state.derived.record_local(local, &state.values, aliases);
                state.values.bind_local(local);
            }
        }
        Ok(())
    }

    let mut initial_state = ValidationState {
        values: ValueBindings::from_signature(signature),
        ..ValidationState::default()
    };
    validate_block(
        function,
        block,
        helpers,
        aliases,
        &mut initial_state,
        &mut 0,
        &mut HashSet::new(),
    )
}

fn validate_direct_lowering_pairs(source: &str) -> Result<(), String> {
    let syntax: File = syn::parse_file(source).map_err(|error| error.to_string())?;
    let mut inventory = SourceInventory::default();
    inventory.visit_file(&syntax);
    let helpers = classify_helpers(&inventory);
    // Validate every function so one run reports each violation instead of
    // stopping at the first; acceptance per function is unchanged.
    let violations: Vec<String> = inventory
        .functions
        .iter()
        .filter_map(|(function, signature, block)| {
            validate_function(function, signature, block, &helpers, &inventory.aliases).err()
        })
        .collect();
    if violations.is_empty() {
        Ok(())
    } else {
        Err(violations.join("\n"))
    }
}

#[test]
fn lowering_guard_rejects_an_orphan_lowering_call() {
    let orphan = r#"
fn build_without_cardinality(fabric: &FabricDef, builder: &mut GraphBuilder) {
    fabric_engine::lower_fabric_to_graph(fabric, ReachabilityScopeContract::Global, builder)
        .unwrap();
}
"#;

    assert!(
        validate_direct_lowering_pairs(orphan).is_err(),
        "every lowering call must require its own exact cardinality and builder construction"
    );
}

#[test]
fn lowering_guard_reports_every_violating_function() {
    let two_violations = r#"
fn first(fabric: &FabricDef, builder: &mut GraphBuilder) {
    fabric_engine::lower_fabric_to_graph(fabric, scope, builder).unwrap();
}

fn exact(fabric: &FabricDef) {
    let plan = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        path, metadata(plan), plan.num_cables,
    ).unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
}

fn second(fabric: &FabricDef) {
    let plan = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        path, metadata(plan), 0,
    ).unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
}
"#;
    let error = validate_direct_lowering_pairs(two_violations).unwrap_err();
    let lines: Vec<_> = error.lines().collect();
    assert_eq!(lines.len(), 2, "{error}");
    assert!(lines[0].starts_with("first:"), "{error}");
    assert!(lines[1].starts_with("second:"), "{error}");
}

#[test]
fn lowering_guard_accepts_only_the_complete_exact_contract() {
    let exact = r#"
fn build(fabric: &FabricDef) {
    let plan = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        path, metadata(plan), plan.num_cables,
    ).unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
}
"#;
    assert_eq!(validate_direct_lowering_pairs(exact), Ok(()));

    let cable_only = exact.replace(
        "GraphBuilder::new_with_exact_lowering_capacity",
        "GraphBuilder::new_with_exact_cable_capacity",
    );
    assert!(validate_direct_lowering_pairs(&cable_only).is_err());

    let detached = exact.replace(
        "fabric_engine::graph_lowering_cardinality(fabric).unwrap();",
        "plan;",
    );
    assert!(
        validate_direct_lowering_pairs(&detached).is_err(),
        "an exact-looking constructor must remain attached to the owned cardinality contract"
    );
}

#[test]
fn lowering_guard_accepts_only_an_exact_file_free_scratch_planner() {
    let exact = r#"
fn build(fabric: &FabricDef, other: &FabricDef) {
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let metadata = metadata(&cardinality);
    let mut plan = GraphScratchPlanner::new(
        metadata.clone(), cardinality.num_cables, max_bytes,
    ).unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut plan).unwrap();
}
"#;
    assert_eq!(validate_direct_lowering_pairs(exact), Ok(()));
    let qualified = exact.replace(
        "GraphScratchPlanner::new",
        "fabric_graph::builder::GraphScratchPlanner::new",
    );
    assert_eq!(validate_direct_lowering_pairs(&qualified), Ok(()));

    let optional = exact.replace(
        "GraphScratchPlanner::new",
        "GraphScratchPlanner::new_with_optional_budget",
    );
    assert_eq!(validate_direct_lowering_pairs(&optional), Ok(()));
    let qualified_optional = optional.replace(
        "GraphScratchPlanner::new_with_optional_budget",
        "fabric_graph::builder::GraphScratchPlanner::new_with_optional_budget",
    );
    assert_eq!(validate_direct_lowering_pairs(&qualified_optional), Ok(()));
    assert!(validate_direct_lowering_pairs(
        &optional.replace("GraphScratchPlanner::", "foreign::GraphScratchPlanner::")
    )
    .is_err());
    assert!(validate_direct_lowering_pairs(
        &optional.replace("cardinality.num_cables,", "guessed_num_cables,")
    )
    .is_err());

    for (case, changed) in [
        ("foreign sink", exact.replace("GraphScratchPlanner::new", "OtherPlanner::new")),
        ("foreign path", exact.replace("GraphScratchPlanner::new", "foreign::GraphScratchPlanner::new")),
        ("missing ceiling", exact.replace("cardinality.num_cables, max_bytes,", "cardinality.num_cables,")),
        ("extra argument", exact.replace("cardinality.num_cables, max_bytes,", "cardinality.num_cables, max_bytes, extra,")),
        ("detached metadata", exact.replace("metadata.clone(),", "unrelated_metadata,")),
        ("guessed cable count", exact.replace("cardinality.num_cables,", "guessed_num_cables,")),
        ("mixed cardinality", exact.replace("let metadata = metadata(&cardinality);",
            "let other_cardinality = fabric_engine::graph_lowering_cardinality(other).unwrap();\n    let metadata = metadata(&other_cardinality);")),
        ("unnamed fabric", exact.replace("graph_lowering_cardinality(fabric)", "graph_lowering_cardinality(&native.fabric)")),
        ("different fabric", exact.replace("lower_fabric_to_graph(fabric,", "lower_fabric_to_graph(other,")),
        ("shadowed fabric", exact.replace("let mut plan =", "let fabric = other;\n    let mut plan =")),
        ("reused sink", exact.replace(
            "fabric_engine::lower_fabric_to_graph(fabric, scope, &mut plan).unwrap();",
            "fabric_engine::lower_fabric_to_graph(fabric, scope, &mut plan).unwrap();\n    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut plan).unwrap();")),
    ] {
        assert!(validate_direct_lowering_pairs(&changed).is_err(), "accepted {case}");
    }
}

#[test]
fn lowering_guard_rejects_detached_cardinality_and_unrelated_builders() {
    let detached_cardinality = r#"
fn build(fabric: &FabricDef) {
    let _plan = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        path, metadata, guessed_num_cables,
    ).unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
}
"#;
    assert!(
        validate_direct_lowering_pairs(detached_cardinality).is_err(),
        "a file-local cardinality call must not bless an unrelated exact constructor"
    );

    let unrelated_builder = r#"
fn unrelated_plan(fabric: &FabricDef) {
    let plan = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let _other = GraphBuilder::new_with_exact_lowering_capacity(
        path, metadata(&plan), plan.num_cables,
    ).unwrap();
}

fn lower_with_borrowed_builder(
    fabric: &FabricDef,
    builder: &mut GraphBuilder,
) {
    fabric_engine::lower_fabric_to_graph(fabric, scope, builder).unwrap();
}
"#;
    assert!(
        validate_direct_lowering_pairs(unrelated_builder).is_err(),
        "an exact builder in another function must not bless a borrowed lowering sink"
    );

    let mismatched_fabric = r#"
fn build(fabric: &FabricDef, other: &FabricDef) {
    let plan = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        path, metadata(&plan), plan.num_cables,
    ).unwrap();
    fabric_engine::lower_fabric_to_graph(other, scope, &mut builder).unwrap();
}
"#;
    assert!(
        validate_direct_lowering_pairs(mismatched_fabric).is_err(),
        "the lowering fabric must be the value that supplied exact cardinality"
    );

    let detached_metadata = r#"
fn build(fabric: &FabricDef) {
    let plan = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        path, unrelated_metadata, plan.num_cables,
    ).unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
}
"#;
    assert!(
        validate_direct_lowering_pairs(detached_metadata).is_err(),
        "vertex and edge metadata must share the cable count's cardinality origin"
    );
}

#[test]
fn lowering_guard_narrowly_accepts_an_exact_builder_helper() {
    let shared_builder = r#"
fn builder_for(fabric: &FabricDef) -> GraphBuilder {
    let plan = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    GraphBuilder::new_with_exact_lowering_capacity(
        path, metadata(&plan), plan.num_cables,
    ).unwrap()
}

fn build(fabric: &FabricDef) {
    let mut builder = builder_for(fabric);
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
}
"#;
    assert_eq!(validate_direct_lowering_pairs(shared_builder), Ok(()));

    let cable_only_helper = shared_builder.replace(
        "new_with_exact_lowering_capacity",
        "new_with_exact_cable_capacity",
    );
    assert!(validate_direct_lowering_pairs(&cable_only_helper).is_err());
}

#[test]
fn lowering_guard_preserves_dataflow_through_nested_scopes() {
    let nested = r#"
fn build(fabric: &FabricDef) {
    let plan = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let run = || {
        let metadata = metadata(&plan);
        let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
            path, metadata, plan.num_cables,
        ).unwrap();
        fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
    };
}
"#;
    assert_eq!(validate_direct_lowering_pairs(nested), Ok(()));

    let shadowed_fabric = nested.replace(
        "let run = || {",
        "let fabric = replacement_fabric;\n    let run = || {",
    );
    assert!(
        validate_direct_lowering_pairs(&shadowed_fabric).is_err(),
        "shadowing the cardinality source must not preserve its exact-plan identity"
    );
}

#[test]
fn lowering_guard_parses_syntax_instead_of_comments_strings_or_imports() {
    let inert_syntax = r#"
use fabric_engine::lower_fabric_to_graph;

const EXAMPLE: &str = "lower_fabric_to_graph(fake, fake, fake)";

// fabric_engine::lower_fabric_to_graph(fake, fake, fake);
fn lower_fabric_to_graph_documentation_only() {}
"#;
    assert_eq!(validate_direct_lowering_pairs(inert_syntax), Ok(()));

    let aliased_orphan = r#"
use fabric_engine::lower_fabric_to_graph as lower;

fn build(fabric: &FabricDef, builder: &mut GraphBuilder) {
    lower(fabric, scope, builder).unwrap();
}
"#;
    assert!(validate_direct_lowering_pairs(aliased_orphan).is_err());
}

#[test]
fn model_has_no_graphir_dependency_or_lowering_api() {
    let root = workspace_root();
    let read = |path: &str| {
        std::fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("read {path}: {e}"))
    };
    // The neutral model remains independent of graph lowering.
    for manifest_path in ["crates/fabric-model/Cargo.toml"] {
        let manifest = read(manifest_path);
        assert!(
            !manifest.contains("fabric-graph"),
            "{manifest_path} production manifest must not depend on fabric-graph"
        );
        assert!(
            !manifest.lines().any(|line| {
                let line = line.trim();
                line.starts_with("graph =")
                    || line.starts_with("default =") && line.contains("graph")
            }),
            "{manifest_path} must not retain a graph feature"
        );
    }
    for path in [
        "crates/fabric-model/src/lib.rs",
        "crates/fabric-model/src/types.rs",
        "crates/fabric-model/src/materialized.rs",
    ] {
        let source = read(path);
        assert!(
            !source.contains("fabric_graph"),
            "{path} must remain GraphIR-independent"
        );
        assert!(
            !source.contains("stream_fabric_to_builder"),
            "{path} must not own or forward GraphIR lowering"
        );
    }
}

#[test]
fn engine_is_the_single_graphir_lowering_owner() {
    let root = workspace_root();
    let engine_manifest = std::fs::read_to_string(root.join("crates/fabric-engine/Cargo.toml"))
        .expect("read fabric-engine manifest");
    let lowering = std::fs::read_to_string(root.join("crates/fabric-engine/src/graph_lowering.rs"))
        .expect("read engine GraphIR lowering owner");
    let verify_manifest = std::fs::read_to_string(root.join("crates/fabric-verify/Cargo.toml"))
        .expect("read graph-only consumer manifest");

    assert!(
        engine_manifest.contains("fabric-graph"),
        "fabric-engine must declare the GraphIR dependency it integrates"
    );
    assert!(
        lowering.contains("pub fn lower_fabric_to_graph"),
        "engine must expose the owning FabricDef-to-GraphIR API"
    );
    assert!(
        !lowering.contains("fabric_expand") && !lowering.contains("ResolvedIntent"),
        "GraphIR lowering must not depend on expansion-layer resolved intent"
    );
    assert!(
        engine_manifest.contains("graph-lowering = [\"dep:fabric-graph\"]")
            && !engine_manifest.contains("fabric-expand"),
        "GraphIR lowering must be an explicit capability with no expansion-layer dependency"
    );
    let verify_production_dependencies = verify_manifest
        .split("[dev-dependencies]")
        .next()
        .expect("production dependency section");
    assert!(
        verify_production_dependencies.contains("features = [\"graph-lowering\"]")
            && !verify_production_dependencies.contains("resolved-scope"),
        "graph-only production consumers must not pull fabric-expand through fabric-engine"
    );

    for relative in [
        "crates/fabric-cli/src",
        "crates/fabric-viewer/src",
        "crates/fabric-verify/src",
    ] {
        for path in rust_sources_under(&root.join(relative)) {
            let source = std::fs::read_to_string(&path).expect("read producer source file");
            assert!(
                !source.contains("stream_fabric_to_builder"),
                "{} still calls the DSL GraphIR facade",
                path.display()
            );
        }
    }
}

#[test]
fn direct_cardinality_aware_builders_preserve_the_complete_exact_plan() {
    // Every producer that directly pairs the exact cardinality API with GraphIR
    // lowering must use the constructor that preserves vertices, edges, and
    // cables as checked obligations rather than allocation hints.
    let root = workspace_root();
    let mut violations = Vec::new();
    for source_root in [root.join("crates"), root.join("tests")] {
        for path in rust_sources_under(&source_root) {
            let relative = path
                .strip_prefix(&root)
                .expect("workspace Rust source is below its root");
            if relative == Path::new("crates/fabric-engine/src/graph_lowering.rs")
                || relative == Path::new("crates/fabric-engine/tests/graph_lowering_boundary.rs")
            {
                continue;
            }

            let source = std::fs::read_to_string(&path).expect("read GraphIR producer source");
            if let Err(error) = validate_direct_lowering_pairs(&source) {
                for violation in error.lines() {
                    violations.push(format!(
                        "{} has an invalid GraphIR lowering path: {violation}",
                        relative.display()
                    ));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "{} GraphIR lowering violation(s):\n{}",
        violations.len(),
        violations.join("\n")
    );
}
