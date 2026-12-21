//! Recheck fixed-rate bandwidth memberships using the physical cable face proof.

use super::*;

pub(super) fn source_summary(
    cx: &BuildCx<'_>,
    contexts: &[Context],
    scopes: &[Scope],
    specs: &Specs,
    classifier: &Classifier<'_, '_>,
    set: &ConstraintSet,
) -> Result<Option<Summary>> {
    let Some(usage) = super::super::paths::source_plain_cable_path_usage(cx)? else {
        return Ok(None);
    };
    let selected: HashSet<(TermKey, u32)> = scopes
        .iter()
        .flat_map(|scope| scope.down.iter().chain(&scope.up))
        .map(|pin| (pin.ty, pin.terminal))
        .collect();
    let mut members_by_pin = HashMap::new();
    let mut link_rates = BTreeMap::new();
    for (owner, classes) in usage.classes() {
        let copies = cx.ids().block(*owner).placements;
        for (link, &count) in classes {
            let n = u128::from(count)
                .checked_mul(copies)
                .context("source member count overflow")?;
            let pin = match (selected.contains(&link.a), selected.contains(&link.b)) {
                (true, false) => link.a,
                (false, true) => link.b,
                (false, false) => continue,
                (true, true) => return Ok(None),
            };
            let choice = *link_rates
                .entry(link)
                .or_insert_with(|| fixed_rate(specs, classifier, link, set));
            let (total, common) = members_by_pin.entry(pin).or_insert((0u128, choice));
            *total = total
                .checked_add(n)
                .context("source member count overflow")?;
            if *common != choice {
                *common = None;
            }
        }
    }
    let mut rates = BTreeMap::new();
    let mut summaries = Vec::with_capacity(contexts.len());
    let mut members = 0usize;
    for (context, scope) in contexts.iter().zip(scopes) {
        let weight = cx.ids().block(context.a).placements;
        let mut down_bps = 0u128;
        let mut up_bps = 0u128;
        for (pin, down) in scope
            .down
            .iter()
            .map(|pin| (pin, true))
            .chain(scope.up.iter().map(|pin| (pin, false)))
        {
            let endpoint = (pin.ty, pin.terminal);
            let Some(&(copies, Some((choice_rate, protocol)))) = members_by_pin.get(&endpoint)
            else {
                return Ok(None);
            };
            if copies != cx.ids().block(pin.ty).placements || protocol != scope.protocol {
                return Ok(None);
            }
            let rate = u128::from(choice_rate);
            if down {
                down_bps = down_bps
                    .checked_add(rate)
                    .context("bandwidth sum overflow")?;
            } else {
                up_bps = up_bps.checked_add(rate).context("bandwidth sum overflow")?;
            }
            rates.insert(endpoint, choice_rate);
            members += 1;
        }
        for &(numerator, denominator) in &scope.bounds {
            if !within(
                scope.down.iter().map(|pin| rates[&(pin.ty, pin.terminal)]),
                scope.up.iter().map(|pin| rates[&(pin.ty, pin.terminal)]),
                numerator,
                denominator,
            )? {
                return Ok(None);
            }
        }
        summaries.push(ScopeSum {
            term: context.a,
            target: context.target.clone(),
            target_rel: context.target_rel.clone(),
            weight,
            down_bps,
            up_bps,
            bounds: scope.bounds.clone(),
            member_rates: Vec::new(),
            instance: None,
            except: Vec::new(),
            under: None,
            except_under: Vec::new(),
        });
    }
    Ok(Some(Summary {
        scopes: summaries,
        members,
        links_read: link_rates.len(),
        rates,
        resolved_modes: ResolvedLinkModes::default(),
    }))
}

fn fixed_rate(
    specs: &Specs,
    classifier: &Classifier<'_, '_>,
    link: &FlatLink,
    constraints: &ConstraintSet,
) -> Option<(u64, Protocol)> {
    let RouteEval::Choices(options) = specs
        .eval_link(classifier, link, &[], &[], None, constraints, &[])
        .ok()?
    else {
        return None;
    };
    let [choice] = options.as_slice() else {
        return None;
    };
    Some((choice.rate, choice.protocol))
}

pub(super) fn verify(
    stored: &crate::model_store::StoredModel,
    scopes: &[StoredScopeCtx],
    specs: &Specs,
    classifier: &Classifier<'_, '_>,
) -> Result<Option<super::super::paths::ClosedPathClasses>> {
    let Some(usage) = super::super::paths::prove_plain_cable_path_usage(stored)? else {
        return Ok(None);
    };
    let verified = verify_usage(
        &usage,
        &|term| {
            stored
                .model
                .placement_counts
                .get(&term)
                .copied()
                .unwrap_or(0)
        },
        scopes,
        specs,
        classifier,
    )?;
    Ok(verified.then(|| usage.into_classes()))
}

fn verify_usage(
    usage: &super::super::paths::PlainCablePathUsage,
    copies_of: &impl Fn(TermKey) -> u128,
    scopes: &[StoredScopeCtx],
    specs: &Specs,
    classifier: &Classifier<'_, '_>,
) -> Result<bool> {
    // Only a single specification mode is possible on every cable. The
    // subsequent declaration-local geometry check verifies that mode and rate
    // at every installed cable slot, including ones outside these scopes.
    if specs
        .cables
        .iter()
        .enumerate()
        .any(|(i, cable)| cable.is_some() && classifier.single_mode_of(TermKey(i as u32)).is_none())
    {
        return Ok(false);
    }
    let members: HashSet<_> = scopes
        .iter()
        .flat_map(|sc| sc.down.iter().chain(&sc.up))
        .map(|pin| (pin.ty, pin.terminal))
        .collect();
    let empty = crate::verilog_constraints::uninvoked();
    let mut rates = HashMap::new();
    let mut counts = HashMap::<_, u128>::new();
    for (owner, links) in usage.classes() {
        let copies = copies_of(*owner);
        if copies == 0 {
            continue;
        }
        for (link, &count) in links {
            let member = match (members.contains(&link.a), members.contains(&link.b)) {
                (true, false) => link.a,
                (false, true) => link.b,
                (false, false) => continue,
                // The scope-specific pass distinguishes two different scopes
                // from duplicate selections on the same physical connection.
                (true, true) => return Ok(false),
            };
            let Some(rate) = fixed_rate(specs, classifier, link, &empty) else {
                return Ok(false);
            };
            if rates.insert(member, rate).is_some_and(|old| old != rate) {
                return Ok(false);
            }
            let n = u128::from(count)
                .checked_mul(copies)
                .context("bandwidth route count overflow")?;
            let total = counts.entry(member).or_default();
            *total = total
                .checked_add(n)
                .context("bandwidth member count overflow")?;
        }
    }
    // The face proof excludes reused terminals and unclosed cable lanes.
    // Exactly one incidence per placed device therefore covers all placements
    // of the terminal, including each particular authored cell selector.
    if members
        .iter()
        .any(|k| counts.get(k).copied().unwrap_or(0) != copies_of(k.0))
    {
        return Ok(false);
    }
    for scope in scopes {
        if copies_of(scope.author) == 0 {
            continue;
        }
        let member_rates = |pins: &[Pin]| -> Option<Vec<u64>> {
            pins.iter()
                .map(|p| {
                    let (rate, proto) = rates.get(&(p.ty, p.terminal))?;
                    (proto == &scope.protocol).then_some(*rate)
                })
                .collect()
        };
        let (Some(down), Some(up)) = (member_rates(&scope.down), member_rates(&scope.up)) else {
            return Ok(false);
        };
        for &(n, d) in &scope.bounds {
            ensure!(
                within(down.iter().copied(), up.iter().copied(), n, d)?,
                "{}",
                words::BOUND_EXCEEDED
            );
        }
    }
    Ok(true)
}
