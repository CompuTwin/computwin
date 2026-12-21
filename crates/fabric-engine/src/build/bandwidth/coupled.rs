//! Coupled oversubscription and joint mode-phase solver.
use super::*;

/// A run of cables of one scope, in depth-first order, that share one mode domain and one side of
/// the bound (RT-ARCH-1020 (b)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CableRun {
    /// The cables of the run.
    pub count: u128,
    /// The cables carry the downlink members (their rate counts against the bound), else the
    /// uplink members.
    pub down: bool,
    /// The rate of each admitted mode, in mode-name order.
    pub rates: Vec<u64>,
}

/// The mode each cable of a scope takes under the flat search (RT-ARCH-1020 (b)), as runs: for
/// every run, the (mode index, cables) phases in order, the cables of a run taking them one after
/// another. The flat `select` ranks the feasible assignments by the vector of (cable, mode name),
/// so the cables, in order, each take the first mode name for which some completion still meets
/// every bound. A bound `down * d <= up * n` is met by a completion exactly when it is met with
/// every later down cable at its smallest rate and every later up cable at its largest, so a
/// mode costs the slack of a bound a fixed amount (`d * (rate - smallest)` for a down cable,
/// `n * (largest - rate)` for an up cable) and the slack only falls: the mode of a cable never
/// moves to an earlier name, and a run is split at the cable where the slack no longer pays for
/// the mode. `None`: no assignment meets the bounds (the flat build's bound-exceeded words).
pub fn mode_phases(runs: &[CableRun], bounds: &[(u64, u64)]) -> Option<Vec<Vec<(usize, u128)>>> {
    let best = |run: &CableRun| -> (u64, u64) {
        (
            run.rates.iter().copied().min().unwrap_or(0),
            run.rates.iter().copied().max().unwrap_or(0),
        )
    };
    // The slack of each bound with every cable at its best.
    let mut slack: Vec<i128> = Vec::with_capacity(bounds.len());
    for &(n, d) in bounds {
        let (mut down, mut up) = (0i128, 0i128);
        for run in runs {
            let (low, high) = best(run);
            let count = i128::try_from(run.count).ok()?;
            if run.down {
                down += count * i128::from(low);
            } else {
                up += count * i128::from(high);
            }
        }
        slack.push(up * i128::from(n) - down * i128::from(d));
    }
    if slack.iter().any(|s| *s < 0) {
        return None;
    }
    let mut out = Vec::with_capacity(runs.len());
    for run in runs {
        let (low, high) = best(run);
        // The cost of each mode against each bound.
        let cost = |mode: usize, bound: usize| -> i128 {
            let (n, d) = bounds[bound];
            let rate = i128::from(run.rates[mode]);
            if run.down {
                i128::from(d) * (rate - i128::from(low))
            } else {
                i128::from(n) * (i128::from(high) - rate)
            }
        };
        let mut phases: Vec<(usize, u128)> = Vec::new();
        let mut left = run.count;
        while left > 0 {
            let mode = (0..run.rates.len())
                .find(|&m| (0..bounds.len()).all(|b| cost(m, b) <= slack[b]))?;
            let mut take = left;
            for (b, s) in slack.iter().enumerate() {
                let c = cost(mode, b);
                if c > 0 {
                    take = take.min(u128::try_from(*s / c).ok()?);
                }
            }
            // The mode is feasible for one cable, so `take` is at least one.
            for (b, s) in slack.iter_mut().enumerate() {
                *s -= i128::try_from(take).ok()? * cost(mode, b);
            }
            match phases.last_mut() {
                Some((previous, n)) if *previous == mode => *n += take,
                _ => phases.push((mode, take)),
            }
            left -= take;
        }
        out.push(phases);
    }
    Some(out)
}

/// A class of cables that the bounds cannot tell apart: one mode domain and one coefficient per
/// bound (RT-ARCH-1020 (b), coupled bounds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JointClass {
    /// The rate of each admitted mode, in mode-name order.
    pub rates: Vec<u64>,
    /// Per bound `down * d <= up * n`: `+d` for a cable of the down set, `-n` for a cable of the
    /// up set, `0` for a cable the bound does not name. A bound holds when the sum over the
    /// cables of `coefficient * rate` is at most zero.
    pub coefficients: Vec<i128>,
}

/// The search work of the coupled bounds ran past the authored candidate budget: the flat build's
/// resource limit, with its words.
pub const JOINT_BUDGET_WORDS: &str =
    "aggregate bandwidth mode assignments exceed remaining candidate budget";

/// Whether some assignment of the `remaining` cables of each class meets every bound, given the
/// sums `fixed` of the cables already decided: an integer program over the counts of each (class,
/// mode), searched exactly with a bound per constraint. Each node of the search costs one unit of
/// `budget`.
pub(super) fn joint_feasible(
    classes: &[JointClass],
    remaining: &[u128],
    fixed: &[i128],
    budget: &mut usize,
) -> Result<bool> {
    let bounds = fixed.len();
    let cost = |class: usize, mode: usize, bound: usize| -> i128 {
        classes[class].coefficients[bound] * i128::from(classes[class].rates[mode])
    };
    // The least contribution of one cable of each class to each bound.
    let least = |class: usize, bound: usize| -> i128 {
        (0..classes[class].rates.len())
            .map(|mode| cost(class, mode, bound))
            .min()
            .unwrap_or(0)
    };
    // `tail[k][j]`: the least contribution of classes `k..` to bound `j`.
    let mut tail = vec![vec![0i128; bounds]; classes.len() + 1];
    for class in (0..classes.len()).rev() {
        for bound in 0..bounds {
            tail[class][bound] = tail[class + 1][bound]
                + i128::try_from(remaining[class]).unwrap_or(i128::MAX) * least(class, bound);
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn descend(
        classes: &[JointClass],
        remaining: &[u128],
        tail: &[Vec<i128>],
        cost: &dyn Fn(usize, usize, usize) -> i128,
        least: &dyn Fn(usize, usize) -> i128,
        class: usize,
        mode: usize,
        left: u128,
        sums: &mut Vec<i128>,
        budget: &mut usize,
    ) -> Result<bool> {
        *budget = budget.checked_sub(1).ok_or_else(|| {
            anyhow::Error::from(crate::verilog_resolution::ResolutionFailure::ResourceLimit(
                JOINT_BUDGET_WORDS.into(),
            ))
        })?;
        if class == classes.len() {
            return Ok(sums.iter().all(|s| *s <= 0));
        }
        let last = mode + 1 == classes[class].rates.len();
        let bounds = sums.len();
        let left_i = i128::try_from(left).unwrap_or(i128::MAX);
        // The most cables of this mode that every bound still allows, the rest of the class and
        // the later classes at their least: the bound only grows with the count.
        let mut most = left;
        for j in 0..bounds {
            let slack = -(sums[j] + left_i * least(class, j) + tail[class + 1][j]);
            if slack < 0 {
                return Ok(false);
            }
            let extra = cost(class, mode, j) - least(class, j);
            if extra > 0 {
                most = most.min(u128::try_from(slack / extra).unwrap_or(u128::MAX));
            }
        }
        let counts: Vec<u128> = if last {
            if most < left {
                return Ok(false);
            }
            vec![left]
        } else {
            (0..=most).rev().collect()
        };
        for take in counts {
            let take_i = i128::try_from(take).unwrap_or(i128::MAX);
            for j in 0..bounds {
                sums[j] += take_i * cost(class, mode, j);
            }
            let rest = left - take;
            let found = if last {
                let next = class + 1;
                let first = remaining.get(next).copied().unwrap_or(0);
                descend(
                    classes, remaining, tail, cost, least, next, 0, first, sums, budget,
                )
            } else {
                descend(
                    classes,
                    remaining,
                    tail,
                    cost,
                    least,
                    class,
                    mode + 1,
                    rest,
                    sums,
                    budget,
                )
            };
            for j in 0..bounds {
                sums[j] -= take_i * cost(class, mode, j);
            }
            if found? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    if classes.is_empty() {
        return Ok(fixed.iter().all(|s| *s <= 0));
    }
    let mut sums = fixed.to_vec();
    if (0..bounds).any(|j| sums[j] + tail[0][j] > 0) {
        return Ok(false);
    }
    descend(
        classes,
        remaining,
        &tail,
        &cost,
        &least,
        0,
        0,
        remaining[0],
        &mut sums,
        budget,
    )
}

/// The mode each cable takes under the flat search when the bounds share cables (RT-ARCH-1020 (b)):
/// the least vector of mode names in the order of the cables among the assignments that meet every
/// bound. `order` is the class of each cable in order. The cables, in order, each take the first
/// mode name for which [`joint_feasible`] still holds; the cables of a run of one class are
/// exchangeable, so the feasible count of a mode only falls and the run is cut by searching it
/// (O(log) oracle calls), never cable by cable. `Ok(None)`: no assignment meets the bounds.
pub fn joint_phases(
    classes: &[JointClass],
    order: &[usize],
    bounds: usize,
    budget: &mut usize,
) -> Result<Option<Vec<(usize, Vec<(usize, u128)>)>>> {
    let mut remaining = vec![0u128; classes.len()];
    for class in order {
        remaining[*class] += 1;
    }
    let mut fixed = vec![0i128; bounds];
    if !joint_feasible(classes, &remaining, &fixed, budget)? {
        return Ok(None);
    }
    let mut runs: Vec<(usize, u128)> = Vec::new();
    for class in order {
        match runs.last_mut() {
            Some((last, n)) if last == class => *n += 1,
            _ => runs.push((*class, 1)),
        }
    }
    let mut out = Vec::with_capacity(runs.len());
    for (class, count) in runs {
        let mut phases: Vec<(usize, u128)> = Vec::new();
        let mut left = count;
        while left > 0 {
            let mut taken = None;
            for mode in 0..classes[class].rates.len() {
                let apply = |t: u128, fixed: &[i128], remaining: &[u128]| {
                    let mut f = fixed.to_vec();
                    for (j, value) in f.iter_mut().enumerate() {
                        *value += i128::try_from(t).unwrap_or(i128::MAX)
                            * classes[class].coefficients[j]
                            * i128::from(classes[class].rates[mode]);
                    }
                    let mut r = remaining.to_vec();
                    r[class] -= t;
                    (f, r)
                };
                let holds = |t: u128, budget: &mut usize| -> Result<bool> {
                    let (f, r) = apply(t, &fixed, &remaining);
                    joint_feasible(classes, &r, &f, budget)
                };
                if !holds(1, budget)? {
                    continue;
                }
                // The largest count of this mode that stays feasible: monotone, so searched.
                let (mut low, mut high) = (1u128, left);
                while low < high {
                    let mid = low + (high - low).div_ceil(2);
                    if holds(mid, budget)? {
                        low = mid;
                    } else {
                        high = mid - 1;
                    }
                }
                taken = Some((mode, low));
                break;
            }
            let (mode, t) = taken.expect("the best mode of a feasible state is feasible");
            for (j, value) in fixed.iter_mut().enumerate() {
                *value += i128::try_from(t).unwrap_or(i128::MAX)
                    * classes[class].coefficients[j]
                    * i128::from(classes[class].rates[mode]);
            }
            remaining[class] -= t;
            match phases.last_mut() {
                Some((previous, n)) if *previous == mode => *n += t,
                _ => phases.push((mode, t)),
            }
            left -= t;
        }
        out.push((class, phases));
    }
    Ok(Some(out))
}

/// One instance of a scope context that the coupled bounds decided: its member rates.
pub(super) struct SolvedInstance {
    context: usize,
    base: Vec<super::super::ids::LocalCell>,
    down: Vec<u64>,
    up: Vec<u64>,
}

/// The joint decision of the bounds that share cables (RT-ARCH-1020 (b)): one decision per
/// physical cable, the least assignment in the order of the cables' first member pin, found by
/// [`joint_phases`]. `starts` are the scope instances the closure begins from: through the
/// cell-level wiring (`lane_path`) of each member pin, the far end of a member cable that is a
/// member pin of another instance pulls that instance in. Every enumeration and node of the
/// search is charged to `budget`; past it the error is flat's resource limit.
#[allow(clippy::too_many_arguments)]
#[derive(Clone)]
pub(super) struct ProvisionalSplit {
    pub(super) prov_idx: usize,
    pub(super) canon: FlatLink,
    pub(super) end_modes: (String, String),
    pub(super) weight: u128,
}

pub(super) fn commit_link_split(
    resolved_modes: &mut ResolvedLinkModes,
    canon: FlatLink,
    end_modes: (String, String),
    weight: u128,
) {
    if weight == 0 {
        return;
    }
    let splits = resolved_modes.link_splits.entry((canon, None)).or_default();
    if let Some(existing) = splits.iter_mut().find(|(m, _)| *m == end_modes) {
        existing.1 += weight;
    } else {
        splits.push((end_modes, weight));
    }
}

pub(super) struct CoupledResult {
    pub(super) summary: Summary,
    pub(super) main_weights: Vec<u128>,
    pub(super) coupled_tg_checks: Vec<(
        TermKey,
        Vec<super::super::placement_runs::Hop>,
        Vec<LocalCell>,
        TermKey,
        String,
        Option<u64>,
    )>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn solve_problem_with<W: WireSource + Structure>(
    source: &W,
    classifier: &Classifier<'_, '_>,
    specs: &Specs,
    contexts: &[Context],
    scopes: &[Scope],
    relevant_obs: &[&ConstraintObligation],
    set: &ConstraintSet,
    starts: Vec<(usize, Vec<super::super::ids::LocalCell>)>,
    clauses_for: &dyn Fn(&[(TermKey, Vec<LocalCell>)]) -> Vec<PassiveNetClause>,
    objectives: &[String],
    budget: &mut usize,
) -> R<(
    Vec<SolvedInstance>,
    Vec<Vec<super::super::ids::LocalCell>>,
    Vec<(
        Vec<Vec<super::super::ids::LocalCell>>,
        FlatLink,
        Vec<ChoiceOption>,
        usize,
    )>,
)> {
    use super::super::constraints::render_chain_in;
    use super::super::ids::LocalCell;
    use super::super::internal::LocalPin;
    use super::super::wiring::{lane_path, terms_along, Pinned};
    let root = source.root();
    let over = || -> Stop {
        Stop::Fail(anyhow::Error::from(
            crate::verilog_resolution::ResolutionFailure::ResourceLimit(JOINT_BUDGET_WORDS.into()),
        ))
    };
    struct Inst {
        context: usize,
        base: Vec<LocalCell>,
        bounds: std::ops::Range<usize>,
    }
    struct Member {
        inst: usize,
        down: bool,
        cable: usize,
    }
    let mut insts: Vec<Inst> = Vec::new();
    let mut index: HashMap<(usize, Vec<LocalCell>), usize> = HashMap::new();
    let mut ratios: Vec<(u64, u64)> = Vec::new();
    let mut add = |context: usize,
                   base: Vec<LocalCell>,
                   budget: &mut usize,
                   insts: &mut Vec<Inst>|
     -> R<usize> {
        if let Some(at) = index.get(&(context, base.clone())) {
            return Ok(*at);
        }
        *budget = budget.checked_sub(1).ok_or_else(over)?;
        let start = ratios.len();
        ratios.extend(scopes[context].bounds.iter().copied());
        insts.push(Inst {
            context,
            base: base.clone(),
            bounds: start..ratios.len(),
        });
        index.insert((context, base), insts.len() - 1);
        Ok(insts.len() - 1)
    };
    for (ci, base) in starts {
        add(ci, base, budget, &mut insts)?;
    }
    let mut cable_ids: HashMap<Vec<LocalCell>, usize> = HashMap::new();
    let mut domains: Vec<Vec<ChoiceOption>> = Vec::new();
    let mut route_links: Vec<FlatLink> = Vec::new();
    let mut route_cable_lists: Vec<Vec<Vec<LocalCell>>> = Vec::new();
    let mut first_key: Vec<String> = Vec::new();
    let mut sparse: Vec<Vec<(usize, i128)>> = Vec::new();
    let mut members: Vec<Member> = Vec::new();
    let mut at = 0usize;
    while at < insts.len() {
        let (ci, base, bounds) = {
            let inst = &insts[at];
            (inst.context, inst.base.clone(), inst.bounds.clone())
        };
        let inst_index = at;
        at += 1;
        let scope = &scopes[ci];
        for (pin, down) in scope
            .down
            .iter()
            .map(|p| (p, true))
            .chain(scope.up.iter().map(|p| (p, false)))
        {
            let absolute: Vec<LocalCell> = base
                .iter()
                .copied()
                .chain(pin.chain.iter().map(|(_, cell)| *cell))
                .collect();
            let start = Pinned {
                chain: absolute.clone(),
                pin: LocalPin(pin.terminal),
            };
            let Some(path) = lane_path(source, &start)? else {
                return fail(words::NO_COMPLETED_ROUTE);
            };
            let cables_in_path: Vec<Vec<LocalCell>> = path.cables().cloned().collect();
            let Some(first_cable) = cables_in_path.first().cloned() else {
                return fail(words::NO_COMPLETED_ROUTE);
            };
            let type_of = |chain: &[LocalCell]| source.term_at(root, chain);
            let steps: Vec<StepSig> = path
                .steps
                .iter()
                .map(|s| match s {
                    Step::Segment { cable, from, to } => StepSig {
                        cable: true,
                        ty: type_of(cable),
                        pin_in: from.0,
                        pin_out: to.0,
                    },
                    Step::Crossing { panel, from, to } => StepSig {
                        cable: false,
                        ty: type_of(panel),
                        pin_in: from.0,
                        pin_out: to.0,
                    },
                })
                .collect();
            let far_ty = type_of(&path.end.chain);
            if !specs
                .terminal_sig(far_ty, path.end.pin.0)
                .is_some_and(|sig| sig.is_device)
            {
                return fail(words::NO_COMPLETED_ROUTE);
            }
            let link = FlatLink {
                a: (pin.ty, pin.terminal),
                steps,
                b: (far_ty, path.end.pin.0),
            };
            let root_cables: Vec<(TermKey, Vec<LocalCell>)> =
                cables_in_path.iter().map(|c| (root, c.clone())).collect();
            let nc = clauses_for(&root_cables);
            let choices = match specs.eval_link(
                classifier,
                &link,
                &nc,
                objectives,
                None,
                set,
                relevant_obs,
            )? {
                RouteEval::Incomplete => {
                    return Err(Stop::Fail(crate::verilog_bandwidth::incomplete_with(
                        relevant_obs.iter().copied(),
                        set,
                    )));
                }
                RouteEval::NoMode => {
                    return Err(Stop::Fail(
                        ConstraintRejection::new(
                            "no configured mode satisfies aggregate route hard clauses",
                        )
                        .with_obligations(relevant_obs.iter().copied(), set)
                        .into(),
                    ));
                }
                RouteEval::Choices(c) => c,
            };
            // The path of the member pin, ordered by `compare_paths`: the placement of the block
            // and the pin's own path below it.
            let key = {
                let terms = terms_along(source, root, &base);
                let placed: Chain = base
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (terms[i], *c))
                    .collect();
                join(&render_chain_in(source, &placed), &pin.selector)
            };
            let next = domains.len();
            let id = *cable_ids.entry(first_cable.clone()).or_insert(next);
            for cab in &cables_in_path {
                cable_ids.entry(cab.clone()).or_insert(id);
            }
            if id == domains.len() {
                domains.push(choices);
                route_links.push(link);
                route_cable_lists.push(cables_in_path);
                first_key.push(key.clone());
                sparse.push(Vec::new());
            } else {
                if fabric_model::path_order::compare_paths(&key, &first_key[id]).is_lt() {
                    first_key[id] = key.clone();
                }
            }
            for (j, &(n, d)) in bounds.clone().zip(&scope.bounds) {
                let coefficient = if down { i128::from(d) } else { -i128::from(n) };
                sparse[id].push((j, coefficient));
            }
            members.push(Member {
                inst: inst_index,
                down,
                cable: id,
            });
            // Either endpoint may be a member pin of another instance: that instance is touched.
            for &(ep_chain, ep_pin) in
                &[(&absolute, pin.terminal), (&path.end.chain, path.end.pin.0)]
            {
                for (c2, scope2) in scopes.iter().enumerate() {
                    for pin2 in scope2.down.iter().chain(&scope2.up) {
                        let len = pin2.chain.len();
                        if pin2.terminal != ep_pin || ep_chain.len() < len {
                            continue;
                        }
                        let (prefix, tail) = ep_chain.split_at(ep_chain.len() - len);
                        if tail.iter().zip(&pin2.chain).any(|(x, (_, y))| x != y) {
                            continue;
                        }
                        if terms_along(source, root, prefix).last() != Some(&contexts[c2].a) {
                            continue;
                        }
                        add(c2, prefix.to_vec(), budget, &mut insts)?;
                        break;
                    }
                }
            }
        }
    }
    let total_bounds = ratios.len();
    let dense = |cable: usize| -> Vec<i128> {
        let mut row = vec![0i128; total_bounds];
        for (j, c) in &sparse[cable] {
            row[*j] += *c;
        }
        row
    };
    let mut classes: Vec<JointClass> = Vec::new();
    let mut class_of: Vec<usize> = vec![0; domains.len()];
    for (cable, choices) in domains.iter().enumerate() {
        let rates: Vec<u64> = choices.iter().map(|c| c.rate).collect();
        let class = JointClass {
            rates,
            coefficients: dense(cable),
        };
        class_of[cable] = classes.iter().position(|k| *k == class).unwrap_or_else(|| {
            classes.push(class);
            classes.len() - 1
        });
    }
    let mut order: Vec<usize> = (0..domains.len()).collect();
    order.sort_by(|a, b| fabric_model::path_order::compare_paths(&first_key[*a], &first_key[*b]));
    let sequence: Vec<usize> = order.iter().map(|c| class_of[*c]).collect();
    let Some(runs) = joint_phases(&classes, &sequence, total_bounds, budget)? else {
        return Err(Stop::Fail(
            ConstraintRejection::new(words::BOUND_EXCEEDED)
                .with_obligations(relevant_obs.iter().copied(), set)
                .into(),
        ));
    };
    let mut mode_of: Vec<usize> = vec![0; domains.len()];
    let mut place = 0usize;
    for (_, phases) in &runs {
        for (mode, count) in phases {
            for _ in 0..*count {
                mode_of[order[place]] = *mode;
                place += 1;
            }
        }
    }
    let rate = |cable: usize| domains[cable][mode_of[cable]].rate;
    let mut out = Vec::with_capacity(insts.len());
    for (i, inst) in insts.iter().enumerate() {
        let mine: Vec<&Member> = members.iter().filter(|m| m.inst == i).collect();
        let down: Vec<u64> = mine
            .iter()
            .filter(|m| m.down)
            .map(|m| rate(m.cable))
            .collect();
        let up: Vec<u64> = mine
            .iter()
            .filter(|m| !m.down)
            .map(|m| rate(m.cable))
            .collect();
        for &(n, d) in &scopes[inst.context].bounds {
            if !within(down.iter().copied(), up.iter().copied(), n, d)? {
                return fail("the joint modes of the bounds do not meet a bound");
            }
        }
        out.push(SolvedInstance {
            context: inst.context,
            base: inst.base.clone(),
            down,
            up,
        });
    }
    let cables: Vec<Vec<LocalCell>> = route_cable_lists
        .iter()
        .flat_map(|list| list.iter().cloned())
        .collect();
    let solved_routes = route_cable_lists
        .into_iter()
        .zip(route_links)
        .zip(domains)
        .zip(mode_of)
        .map(|(((cabs, link), choices), choice_idx)| (cabs, link, choices, choice_idx))
        .collect();
    Ok((out, cables, solved_routes))
}

/// The bounds of scopes that share cables (RT-ARCH-1020 (b)). The seeds are the contexts whose
/// bound the smallest modes break while a member cable is also a member of another bound.
///
/// A seed context placed once is one problem. A repeated seed is solved from one representative
/// placement (the least); when everything its closure touches lies under one placement of a term
/// `P` (the longest common prefix of the touched placements) and the placements of `P` account for
/// every placement of every seed context in the closure, the problem is a class: it is solved
/// once, charged once, and its entries carry the number of placements of `P` as their weight. A
/// repeated seed whose coupling spans several placements is enumerated (charged before listing).
/// An instance no member cable leads to keeps the per-context result, with the touched ones
/// carved out.
#[allow(clippy::too_many_arguments)]
pub(super) fn coupled_summary_with<W: WireSource + Structure>(
    source: &W,
    classifier: &Classifier<'_, '_>,
    specs: &Specs,
    contexts: &[Context],
    scopes: &[Scope],
    relevant_obs: &[&ConstraintObligation],
    set: &ConstraintSet,
    seeds: &[usize],
    provisional: Vec<(usize, ScopeSum)>,
    provisional_splits: Vec<ProvisionalSplit>,
    members_read: usize,
    links_read: usize,
    mut type_rates: HashMap<(TermKey, u32), (u64, Protocol)>,
    mut resolved_modes: ResolvedLinkModes,
    clauses_for: &dyn Fn(&[(TermKey, Vec<LocalCell>)]) -> Vec<PassiveNetClause>,
    objectives: &[String],
    placements_of: &dyn Fn(TermKey) -> u128,
    list_placements: &mut dyn FnMut(TermKey) -> R<Vec<Chain>>,
) -> R<CoupledResult> {
    use super::super::ids::LocalCell;
    use super::super::placement_runs::{
        contexts_of, count as placement_count, first_chain, first_placement, Hop,
    };
    use super::super::wiring::terms_along;
    let root = source.root();
    let mut budget = candidate_budget();
    let over = || -> Stop {
        Stop::Fail(anyhow::Error::from(
            crate::verilog_resolution::ResolutionFailure::ResourceLimit(JOINT_BUDGET_WORDS.into()),
        ))
    };
    struct Group {
        solved: Vec<SolvedInstance>,
        /// For a class: the hops of the context of `P` (its length is the length of the placement
        /// prefix) and the number of placements they stand for.
        class: Option<(Vec<Hop>, u128)>,
        routes: Vec<(Vec<Vec<LocalCell>>, FlatLink, Vec<ChoiceOption>, usize)>,
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut handled: HashSet<usize> = HashSet::new();
    let mut joint: Vec<(usize, Vec<LocalCell>)> = Vec::new();
    let mut split_targets: Vec<Vec<Hop>> = Vec::new();
    for ctx2 in contexts {
        if ctx2.target.is_empty() {
            continue;
        }
        let tail: Vec<Hop> = ctx2
            .target
            .iter()
            .map(|&(p, c)| super::super::placement_runs::hop_of(p, c))
            .collect();
        if placements_of(ctx2.a) == 1 {
            let mut abs = if ctx2.a == root {
                Vec::new()
            } else if let Some(p) = first_placement(source, ctx2.a) {
                p
            } else {
                continue;
            };
            abs.extend(ctx2.target.iter().copied());
            split_targets.push(
                abs.into_iter()
                    .map(|(p, c)| super::super::placement_runs::hop_of(p, c))
                    .collect(),
            );
        } else {
            for mut base in contexts_of(source, ctx2.a) {
                base.extend(tail.iter().copied());
                split_targets.push(base);
            }
        }
    }
    let owner_for_hops = |hops: &[Hop], w: u128| -> Option<(TermKey, usize)> {
        for k in (1..=hops.len()).rev() {
            let term_k = source.child(hops[k - 1].parent, LocalCell(hops[k - 1].run.start));
            if placements_of(term_k) == w {
                return Some((term_k, k));
            }
        }
        (w == 1).then_some((root, 0))
    };
    let anchor_for_hops = |hops: &[Hop]| -> (TermKey, usize) {
        for k in (1..=hops.len()).rev() {
            let term_k = source.child(hops[k - 1].parent, LocalCell(hops[k - 1].run.start));
            if placements_of(term_k) == placement_count(&hops[..k]) {
                return (term_k, k);
            }
        }
        (root, 0)
    };

    for &ci in seeds {
        if handled.contains(&ci) {
            continue;
        }
        let weight = placements_of(contexts[ci].a);
        if weight > 1 {
            let mut found: Vec<Group> = Vec::new();
            let mut covered: HashMap<usize, u128> = HashMap::new();
            let mut classed = true;
            let mut rem_ctxs = contexts_of(source, contexts[ci].a);
            for split_hops in &split_targets {
                let mut next_ctxs = Vec::with_capacity(rem_ctxs.len());
                for ctx in rem_ctxs {
                    let split_len = ctx.len().min(split_hops.len());
                    let (head, tail) = ctx.split_at(split_len);
                    let split_head = &split_hops[..split_len];
                    if let Some(matched_head) =
                        super::super::placement_runs::intersect(head, split_head)
                    {
                        let mut matched = matched_head;
                        matched.extend_from_slice(tail);
                        next_ctxs.push(matched);
                        for rest_head in super::super::placement_runs::subtract(head, split_head) {
                            let mut rest = rest_head;
                            rest.extend_from_slice(tail);
                            next_ctxs.push(rest);
                        }
                    } else {
                        next_ctxs.push(ctx);
                    }
                }
                rem_ctxs = next_ctxs;
            }
            let mut todo: std::collections::VecDeque<Vec<Hop>> = rem_ctxs
                .into_iter()
                .filter(|c| placement_count(c) > 0)
                .collect();
            while let Some(context) = todo.pop_front() {
                if placement_count(&context) == 0 {
                    continue;
                }
                let rep: Vec<LocalCell> = first_chain(&context).iter().map(|(_, c)| *c).collect();
                let (solved, cables, routes) = solve_problem_with(
                    source,
                    classifier,
                    specs,
                    contexts,
                    scopes,
                    relevant_obs,
                    set,
                    vec![(ci, rep)],
                    clauses_for,
                    objectives,
                    &mut budget,
                )?;
                let effective_base = |inst: &SolvedInstance| -> Vec<LocalCell> {
                    if !inst.base.is_empty() {
                        return inst.base.clone();
                    }
                    contexts[inst.context]
                        .target
                        .iter()
                        .map(|(_, c)| *c)
                        .collect()
                };
                let mut prefix = effective_base(&solved[0]);
                for inst in &solved {
                    let base = effective_base(inst);
                    let keep = prefix.iter().zip(&base).take_while(|(a, b)| a == b).count();
                    prefix.truncate(keep);
                }
                let inside = cables.iter().all(|c| c.starts_with(&prefix));
                if prefix.is_empty() || !inside || prefix.len() > context.len() {
                    classed = false;
                    break;
                }
                let hops: Vec<Hop> = context[..prefix.len()].to_vec();
                let w = placement_count(&hops);
                if w == 0 || (w > 1 && solved.iter().any(|inst| inst.base.len() < hops.len())) {
                    classed = false;
                    break;
                }
                let mut rem_self = vec![context.clone()];
                for inst in &solved {
                    if inst.context == ci && inst.base.len() >= hops.len() {
                        let inst_terms = terms_along(source, root, &inst.base);
                        let mut inst_hops = hops.clone();
                        for i in hops.len()..inst.base.len() {
                            inst_hops.push(super::super::placement_runs::hop_of(
                                inst_terms[i],
                                inst.base[i],
                            ));
                        }
                        if inst_hops.len() == context.len() {
                            rem_self = rem_self
                                .into_iter()
                                .flat_map(|c| {
                                    super::super::placement_runs::subtract(&c, &inst_hops)
                                })
                                .collect();
                            let mut next_todo =
                                std::collections::VecDeque::with_capacity(todo.len());
                            for q in todo {
                                if q.len() == inst_hops.len() {
                                    for piece in
                                        super::super::placement_runs::subtract(&q, &inst_hops)
                                    {
                                        if placement_count(&piece) > 0 {
                                            next_todo.push_back(piece);
                                        }
                                    }
                                } else {
                                    next_todo.push_back(q);
                                }
                            }
                            todo = next_todo;
                        }
                    }
                }
                for piece in rem_self.into_iter().rev() {
                    if placement_count(&piece) > 0 {
                        todo.push_front(piece);
                    }
                }
                let mut count: HashMap<usize, u128> = HashMap::new();
                for inst in &solved {
                    *count.entry(inst.context).or_default() += 1;
                }
                for (c, k) in count {
                    *covered.entry(c).or_default() += k * w;
                }
                found.push(Group {
                    solved,
                    class: Some((hops, w)),
                    routes,
                });
            }
            if classed
                && seeds.iter().all(|c| {
                    covered
                        .get(c)
                        .is_none_or(|k| *k == placements_of(contexts[*c].a))
                })
            {
                for group in &found {
                    for inst in &group.solved {
                        handled.insert(inst.context);
                    }
                }
                groups.extend(found);
                continue;
            }
            if weight > budget as u128 {
                return Err(over());
            }
            let listed = list_placements(contexts[ci].a)?;
            for placement in listed {
                joint.push((ci, placement.into_iter().map(|(_, cell)| cell).collect()));
            }
        } else if let Some(first) = first_placement(source, contexts[ci].a) {
            joint.push((ci, first.into_iter().map(|(_, cell)| cell).collect()));
        }
        handled.insert(ci);
    }
    if !joint.is_empty() {
        let (solved, _, routes) = solve_problem_with(
            source,
            classifier,
            specs,
            contexts,
            scopes,
            relevant_obs,
            set,
            joint,
            clauses_for,
            objectives,
            &mut budget,
        )?;
        groups.push(Group {
            solved,
            class: None,
            routes,
        });
    }
    let chain_of = |base: &[LocalCell]| -> Chain {
        let terms = terms_along(source, root, base);
        base.iter()
            .enumerate()
            .map(|(i, c)| (terms[i], *c))
            .collect()
    };
    let mut main: Vec<(usize, ScopeSum)> = provisional;
    let mut extra: Vec<(usize, ScopeSum)> = Vec::new();
    let mut coupled_tg_checks: Vec<(
        TermKey,
        Vec<Hop>,
        Vec<LocalCell>,
        TermKey,
        String,
        Option<u64>,
    )> = Vec::new();
    for group in &groups {
        let w = group.class.as_ref().map_or(1u128, |(_, w)| *w);
        let exact_owner = group
            .class
            .as_ref()
            .and_then(|(hops, w)| owner_for_hops(hops, *w));
        for (cabs, raw_link, choices, choice_idx) in &group.routes {
            let choice = &choices[*choice_idx];
            for (cab, mode) in cabs.iter().zip(&choice.cables) {
                match (&group.class, exact_owner) {
                    (Some((hops, _)), None) if cab.len() >= hops.len() => {
                        let (anchor_owner, anchor_len) = anchor_for_hops(hops);
                        let sub_hops = hops[anchor_len..].to_vec();
                        let suffix = cab[hops.len()..].to_vec();
                        if sub_hops.is_empty() {
                            if let Some(&last_cell) = suffix.last() {
                                let c_terms =
                                    terms_along(source, anchor_owner, &suffix[..suffix.len() - 1]);
                                let parent_term = *c_terms.last().expect("parent");
                                let c_ty = source.child(parent_term, last_cell);
                                coupled_tg_checks.push((
                                    anchor_owner,
                                    Vec::new(),
                                    suffix.clone(),
                                    c_ty,
                                    mode.clone(),
                                    Some(choice.rate),
                                ));
                            }
                            resolved_modes
                                .cable_overrides
                                .insert((anchor_owner, suffix), mode.clone());
                        } else {
                            let c_terms = terms_along(source, root, cab);
                            if let Some(&c_ty) = c_terms.last() {
                                coupled_tg_checks.push((
                                    anchor_owner,
                                    sub_hops.clone(),
                                    suffix.clone(),
                                    c_ty,
                                    mode.clone(),
                                    Some(choice.rate),
                                ));
                            }
                            let list = resolved_modes
                                .hop_cable_overrides
                                .entry(anchor_owner)
                                .or_default();
                            list.push((sub_hops, suffix, mode.clone()));
                            list.sort_by_key(|(hs, sx, _)| {
                                (hs.len(), placement_count(hs), sx.len())
                            });
                        }
                    }
                    _ => {
                        let (scope_owner, prefix_len) = exact_owner.unwrap_or((root, 0));
                        let rel_cab = if cab.len() >= prefix_len && group.class.is_some() {
                            (scope_owner, cab[prefix_len..].to_vec())
                        } else {
                            (root, cab.clone())
                        };
                        if let Some(&last_cell) = rel_cab.1.last() {
                            let c_terms =
                                terms_along(source, rel_cab.0, &rel_cab.1[..rel_cab.1.len() - 1]);
                            let parent_term = *c_terms.last().expect("parent");
                            let c_ty = source.child(parent_term, last_cell);
                            coupled_tg_checks.push((
                                rel_cab.0,
                                Vec::new(),
                                rel_cab.1.clone(),
                                c_ty,
                                mode.clone(),
                                Some(choice.rate),
                            ));
                        }
                        resolved_modes.cable_overrides.insert(rel_cab, mode.clone());
                    }
                }
            }
            let (a_mode, b_mode) = classifier.selected_end_modes(raw_link, &choice.cables);
            let canon = raw_link.clone().canonical();
            let flipped = canon != *raw_link;
            let end_modes = if flipped {
                (b_mode, a_mode)
            } else {
                (a_mode, b_mode)
            };
            commit_link_split(&mut resolved_modes, canon, end_modes, w);
        }
        for inst in &group.solved {
            let context = &contexts[inst.context];
            let scope = &scopes[inst.context];
            for pin in scope.down.iter().chain(&scope.up) {
                type_rates.remove(&(pin.ty, pin.terminal));
            }
            let (weight, instance, under) = match &group.class {
                None => (1u128, Some(chain_of(&inst.base)), None),
                Some((hops, w)) if inst.base.len() >= hops.len() => (
                    *w,
                    None,
                    Some((hops.clone(), inst.base[hops.len()..].to_vec())),
                ),
                Some((_, w)) => (*w, None, None),
            };
            if let Some((_, entry)) = main.iter_mut().find(|(c, _)| *c == inst.context) {
                entry.weight = entry.weight.saturating_sub(weight);
                match &under {
                    None => entry.except.push(chain_of(&inst.base)),
                    Some(key) => entry.except_under.push(key.clone()),
                }
            }
            extra.push((
                inst.context,
                ScopeSum {
                    term: context.a,
                    target: context.target.clone(),
                    target_rel: context.target_rel.clone(),
                    weight,
                    down_bps: inst.down.iter().map(|r| u128::from(*r)).sum(),
                    up_bps: inst.up.iter().map(|r| u128::from(*r)).sum(),
                    bounds: scope.bounds.clone(),
                    member_rates: scope
                        .down
                        .iter()
                        .chain(&scope.up)
                        .zip(inst.down.iter().chain(&inst.up))
                        .map(|(pin, rate)| (pin.chain.clone(), pin.terminal, *rate))
                        .collect(),
                    instance,
                    except: Vec::new(),
                    under,
                    except_under: Vec::new(),
                },
            ));
        }
    }
    let main_weights: Vec<u128> = main.iter().map(|(_, s)| s.weight).collect();
    for split in provisional_splits {
        let rem = main_weights.get(split.prov_idx).copied().unwrap_or(0);
        if rem > 0 {
            commit_link_split(
                &mut resolved_modes,
                split.canon,
                split.end_modes,
                rem.min(split.weight),
            );
        }
    }
    let mut scopes_out: Vec<ScopeSum> = Vec::new();
    for ci in 0..contexts.len() {
        for (_, entry) in main.iter().filter(|(c, _)| *c == ci) {
            if entry.weight > 0 {
                scopes_out.push(entry.clone());
            }
        }
        for (_, entry) in extra.iter().filter(|(c, _)| *c == ci) {
            scopes_out.push(entry.clone());
        }
    }
    Ok(CoupledResult {
        summary: Summary {
            scopes: scopes_out,
            members: members_read,
            links_read,
            rates: type_rates
                .into_iter()
                .map(|(k, (rate, _))| (k, rate))
                .collect(),
            resolved_modes,
        },
        main_weights,
        coupled_tg_checks,
    })
}
