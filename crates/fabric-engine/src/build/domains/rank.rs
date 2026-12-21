//! Rank and select terminals in natural path order across owned and included members.
use super::{
    member_order, reached_declaration, Decl, MemberAxes, MemberAxis, MemberContext, OwnMembers,
};
use crate::build::{
    placement_runs::{count, Hop},
    BuildCx,
};
use crate::verilog_hops::DUPLICATE_TERMINAL_MESSAGE;
use anyhow::{bail, ensure, Result};
use fabric_model::path_order::compare_segments;
use std::{cmp::Ordering, collections::BTreeMap};

/// Compare physical boxes only within the same terminal and type path. Two
/// such boxes duplicate a terminal precisely when every local run intersects.
pub(super) fn check_disjoint(
    cx: &BuildCx<'_>,
    decls: &[Decl],
    root: usize,
    axes: &mut MemberAxes,
) -> Result<()> {
    let mut by_terminal = BTreeMap::<(&str, Vec<MemberAxis>), Vec<MemberContext>>::new();
    for reached in reached_declaration(decls, root) {
        let d = &decls[reached.decl];
        d.own.share_axes(axes);
        let via = axes.placement(cx, &reached.via, d.term)?;
        for (tail, own) in d.own.boxes() {
            let mut levels = via.clone();
            levels.extend_from_slice(own);
            by_terminal
                .entry((tail, levels.iter().map(|hop| hop.parent).collect()))
                .or_default()
                .push(levels);
        }
    }
    for boxes in by_terminal.values_mut() {
        boxes.sort_unstable();
        for (at, left) in boxes.iter().enumerate() {
            for right in &boxes[at + 1..] {
                if !left.is_empty() && right[0].run.start >= left[0].run.end {
                    break;
                }
                ensure!(
                    !left.iter().zip(right).all(|(lhs, rhs)| {
                        lhs.run.start < rhs.run.end && rhs.run.start < lhs.run.end
                    }),
                    "{DUPLICATE_TERMINAL_MESSAGE}"
                );
            }
        }
    }
    Ok(())
}

pub(in crate::build) fn position_in(
    decls: &[Decl],
    decl: usize,
    path: &str,
) -> Result<Option<u128>> {
    let (before, present) = rank(decls, decl, path)?;
    Ok(present.then_some(before))
}

/// Each included prefix contributes either its whole population, none, or the
/// rank of the suffix. The owned boxes give their own contribution separately.
fn rank(decls: &[Decl], decl: usize, path: &str) -> Result<(u128, bool)> {
    let d = &decls[decl];
    let (mut before, mut present) = d.own.rank_at(path);
    for (scope, child) in &d.includes {
        if let Some(rest) = path
            .strip_prefix(scope)
            .and_then(|rest| rest.strip_prefix('/'))
        {
            let (child_before, child_present) = rank(decls, *child, rest)?;
            ensure!(!(present && child_present), "{DUPLICATE_TERMINAL_MESSAGE}");
            before += child_before;
            present |= child_present;
        } else if member_order(scope, path).is_lt() {
            before += decls[*child].len;
        }
    }
    Ok((before, present))
}

#[derive(Clone, Copy)]
enum Suffix<'a> {
    Decl(usize),
    Box(&'a OwnMembers, &'a [Hop<MemberAxis>], &'a str),
    Terminal,
}

struct Branch<'a> {
    prefix: &'a str,
    suffix: Suffix<'a>,
    members: u128,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Segment<'a>(&'a str);

impl Ord for Segment<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        compare_segments(self.0, other.0)
    }
}

impl PartialOrd for Segment<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

type Groups<'a> = BTreeMap<Segment<'a>, (u128, Vec<Branch<'a>>)>;

/// At a chosen path prefix, read only the next local labels. Whole suffix
/// boxes count as one branch until the requested rank enters that branch.
fn branch<'a>(decls: &'a [Decl], pending: Branch<'a>, groups: &mut Groups<'a>) -> u128 {
    if !pending.prefix.is_empty() {
        let (first, rest) = pending
            .prefix
            .split_once('/')
            .unwrap_or((pending.prefix, ""));
        let group = groups.entry(Segment(first)).or_default();
        group.0 += pending.members;
        group.1.push(Branch {
            prefix: rest,
            ..pending
        });
        return 0;
    }
    match pending.suffix {
        Suffix::Terminal => 1,
        Suffix::Decl(at) => {
            let d = &decls[at];
            for (tail, levels) in d.own.boxes() {
                branch(
                    decls,
                    Branch {
                        prefix: "",
                        suffix: Suffix::Box(&d.own, levels, tail),
                        members: count(levels),
                    },
                    groups,
                );
            }
            for (prefix, child) in &d.includes {
                branch(
                    decls,
                    Branch {
                        prefix,
                        suffix: Suffix::Decl(*child),
                        members: decls[*child].len,
                    },
                    groups,
                );
            }
            0
        }
        Suffix::Box(own, levels, tail) => {
            if let Some((hop, rest)) = levels.split_first() {
                let members = count(rest);
                for prefix in own.labels(*hop) {
                    branch(
                        decls,
                        Branch {
                            prefix,
                            suffix: Suffix::Box(own, rest, tail),
                            members,
                        },
                        groups,
                    );
                }
                0
            } else {
                branch(
                    decls,
                    Branch {
                        prefix: tail,
                        suffix: Suffix::Terminal,
                        members: 1,
                    },
                    groups,
                )
            }
        }
    }
}

pub(super) fn select(decls: &[Decl], decl: usize, mut rank: u128) -> Result<String> {
    let domain = &decls[decl];
    ensure!(
        rank < domain.len,
        "position is past the members of network domain {}",
        domain.name
    );
    let mut path = String::new();
    let mut pending = vec![Branch {
        prefix: "",
        suffix: Suffix::Decl(decl),
        members: domain.len,
    }];
    loop {
        let mut groups = Groups::new();
        let terminals = pending
            .into_iter()
            .map(|pending| branch(decls, pending, &mut groups))
            .sum::<u128>();
        ensure!(terminals <= 1, "{DUPLICATE_TERMINAL_MESSAGE}");
        if rank < terminals {
            return Ok(path);
        }
        rank -= terminals;
        let mut ordered = groups.into_iter();
        let Some((Segment(next), (_, rest))) = ordered.find(|(_, (members, _))| {
            if rank < *members {
                true
            } else {
                rank -= members;
                false
            }
        }) else {
            bail!(
                "position is past the members of network domain {}",
                domain.name
            );
        };
        if !path.is_empty() {
            path.push('/');
        }
        path.push_str(next);
        pending = rest;
    }
}
