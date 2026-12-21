//! The program-wide order of hierarchy paths: natural path order (RT-ARCH-1035).
//!
//! The flat model keeps no cell order (it lists by spelling), and the term model keeps cells in
//! block order, so neither can name "the first N" the same way. This order is defined by the
//! path alone, so every track and every reader that names or pages instances gives the same
//! sequence, and a generate run (`racks[0]` .. `racks[11]`) stays contiguous and in index order.
//!
//! The rules:
//! * Paths compare segment by segment (split at `/`); a path that is a prefix of another comes
//!   first (a parent before its children).
//! * A segment is a base name followed by zero or more index groups `[digits]`. The groups are
//!   read from the raw spelling (a generate index is spelled with raw brackets; an escaped
//!   identifier spells its own brackets as `%5B`/`%5D`, so it never reads as an index). A
//!   `[...]` whose content is not all ASCII digits is part of the base name, not an index.
//! * Two segments compare by base name first: percent-escapes are decoded and the bytes compare
//!   bytewise (so `a%5F` and `a_` have the same base).
//! * Equal base names: the segment without an index comes before the one with indices; then
//!   the indices compare in order, each numerically, a shorter list first when it is a prefix
//!   (`a[1]` before `a[1][0]`). Indices are digit strings of any size and compare without
//!   conversion to a machine integer (leading zeros ignored), so no index overflows.
//! * Ties (`a[01]` against `a[1]`, `a_` against `a%5F`) break on the raw bytes, so the order is
//!   total and `Equal` means identical spelling.
use std::cmp::Ordering;

/// Compare two hierarchy paths in natural path order.
pub fn compare_paths(a: &str, b: &str) -> Ordering {
    let mut left = a.split('/');
    let mut right = b.split('/');
    loop {
        match (left.next(), right.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => match compare_segments(x, y) {
                Ordering::Equal => {}
                other => return other,
            },
        }
    }
}

/// The least of `paths` in natural path order, `None` for none: the name of a cable that carries
/// several segments (RT-ARCH-1029).
pub fn least_path<S: AsRef<str>>(paths: &[S]) -> Option<&str> {
    paths
        .iter()
        .map(AsRef::as_ref)
        .min_by(|a, b| compare_paths(a, b))
}

/// Compare two path segments (no `/`) in natural path order. Allocation-free for the segments of
/// ordinary paths (no percent-escape), because the sorts of millions of member paths run on every
/// core and an allocation per comparison serialises them on the allocator.
pub fn compare_segments(a: &str, b: &str) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let (base_a, groups_a) = split_indices(a);
    let (base_b, groups_b) = split_indices(b);
    let bases = if base_a.contains('%') || base_b.contains('%') {
        decoded(base_a).cmp(&decoded(base_b))
    } else {
        base_a.as_bytes().cmp(base_b.as_bytes())
    };
    bases
        .then_with(|| compare_indices(groups_a, groups_b))
        .then_with(|| a.as_bytes().cmp(b.as_bytes()))
}

/// The base name of a segment and the text of its index groups (`[2][10]` of `racks[2][10]`),
/// read from the end: the groups are the trailing `[digits]` pieces.
fn split_indices(segment: &str) -> (&str, &str) {
    let mut base = segment;
    while let Some((rest, at)) = base
        .strip_suffix(']')
        .and_then(|rest| rest.rfind('[').map(|at| (rest, at)))
    {
        let digits = &rest[at + 1..];
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        base = &rest[..at];
    }
    (base, &segment[base.len()..])
}

/// The digit strings of an index-group text, in order.
fn index_groups(text: &str) -> impl Iterator<Item = &str> {
    text.split(']').filter_map(|group| group.strip_prefix('['))
}

/// A base name with its percent-escapes decoded, as bytes to compare.
fn decoded(base: &str) -> std::borrow::Cow<'_, [u8]> {
    if !base.contains('%') {
        return std::borrow::Cow::Borrowed(base.as_bytes());
    }
    let bytes = base.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[at + 1]), hex(bytes[at + 2])) {
                out.push((h * 16 + l) as u8);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    std::borrow::Cow::Owned(out)
}

/// Index lists compare element by element numerically; a prefix comes first.
fn compare_indices(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (index_groups(a), index_groups(b));
    loop {
        match (left.next(), right.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => match compare_digits(x, y) {
                Ordering::Equal => {}
                other => return other,
            },
        }
    }
}

/// Digit strings of any size by value: leading zeros ignored, then by length, then by digits.
fn compare_digits(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(paths: &[&str]) -> Vec<String> {
        let mut paths: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
        paths.sort_by(|a, b| compare_paths(a, b));
        paths
    }

    /// The comparison as first written, with a vector of index groups per segment.
    fn reference(a: &str, b: &str) -> Ordering {
        fn split(segment: &str) -> (&str, Vec<&str>) {
            let mut base = segment;
            let mut indices = Vec::new();
            while let Some((rest, at)) = base
                .strip_suffix(']')
                .and_then(|rest| rest.rfind('[').map(|at| (rest, at)))
            {
                let digits = &rest[at + 1..];
                if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    break;
                }
                indices.push(digits);
                base = &rest[..at];
            }
            indices.reverse();
            (base, indices)
        }
        let (mut left, mut right) = (a.split('/'), b.split('/'));
        loop {
            match (left.next(), right.next()) {
                (None, None) => return Ordering::Equal,
                (None, Some(_)) => return Ordering::Less,
                (Some(_), None) => return Ordering::Greater,
                (Some(x), Some(y)) => {
                    let ((bx, ix), (by, iy)) = (split(x), split(y));
                    let order = decoded(bx)
                        .cmp(&decoded(by))
                        .then_with(|| {
                            for (p, q) in ix.iter().zip(&iy) {
                                match compare_digits(p, q) {
                                    Ordering::Equal => {}
                                    other => return other,
                                }
                            }
                            ix.len().cmp(&iy.len())
                        })
                        .then_with(|| x.as_bytes().cmp(y.as_bytes()));
                    if order != Ordering::Equal {
                        return order;
                    }
                }
            }
        }
    }

    #[test]
    fn the_allocation_free_comparison_is_the_first_one() {
        let parts = [
            "a",
            "a[0]",
            "a[2]",
            "a[10]",
            "a[2][3]",
            "a[2][10]",
            "a[x]",
            "a[]",
            "a[-1]",
            "ab",
            "a%41",
            "a%2Fb[3]",
            "rack[007]",
            "rack[7]",
            "r[1]x[2]",
            "z",
        ];
        let mut paths = Vec::new();
        for x in parts {
            paths.push(x.to_owned());
            for y in parts {
                paths.push(format!("{x}/{y}"));
            }
        }
        for a in &paths {
            for b in &paths {
                assert_eq!(compare_paths(a, b), reference(a, b), "{a} against {b}");
            }
        }
    }

    #[test]
    fn a_generate_run_is_in_index_order_not_spelling_order() {
        assert_eq!(
            sorted(&["racks[10]", "racks[2]", "racks[0]", "racks[1]", "racks[11]"]),
            ["racks[0]", "racks[1]", "racks[2]", "racks[10]", "racks[11]"]
        );
    }

    #[test]
    fn a_parent_comes_before_its_children_and_segments_decide_level_by_level() {
        assert_eq!(
            sorted(&["a/b[2]/x", "a", "a/b[10]", "a/b[2]", "a/b[2]/x/y", "b"]),
            ["a", "a/b[2]", "a/b[2]/x", "a/b[2]/x/y", "a/b[10]", "b"]
        );
    }

    #[test]
    fn a_segment_without_an_index_comes_before_the_same_base_with_one() {
        assert_eq!(compare_segments("rack", "rack[0]"), Ordering::Less);
        assert_eq!(compare_segments("rack[0]", "rack"), Ordering::Greater);
        // But the base name decides first: `rack` and `rack2` are different bases.
        assert_eq!(compare_segments("rack[9]", "rack2"), Ordering::Less);
    }

    #[test]
    fn indices_of_several_dimensions_compare_in_order_and_a_prefix_comes_first() {
        assert_eq!(
            sorted(&["m[1][10]", "m[1][2]", "m[1]", "m[0][99]", "m[2]"]),
            ["m[0][99]", "m[1]", "m[1][2]", "m[1][10]", "m[2]"]
        );
    }

    #[test]
    fn a_bracket_that_holds_no_digits_is_part_of_the_base_name() {
        // `a[x]` and `a[-1]` are bases, not indexed `a`; `a` itself has no index.
        assert_eq!(
            compare_segments("a[x]", "a[0]"),
            compare_segments("a[x]", "a[0]")
        );
        assert_eq!(compare_segments("a[0]", "a[x]"), Ordering::Less);
        assert_eq!(compare_segments("a", "a[]"), Ordering::Less);
        // The base `a[-1]` is longer than the base `a`.
        assert_eq!(compare_segments("a[-1]", "a[5]"), Ordering::Greater);
    }

    #[test]
    fn an_escaped_identifier_compares_unescaped_and_its_brackets_are_not_an_index() {
        // `%5F` is `_`: the same base as `a_`, so the raw spelling breaks the tie.
        assert_eq!(compare_segments("a%5F", "a_"), "a%5F".cmp("a_"));
        assert_ne!(compare_segments("a%5F", "a_"), Ordering::Equal);
        assert_eq!(compare_segments("a%5F[2]", "a_[10]"), Ordering::Less);
        // An escaped `[3]` is part of the name, never an index: its base is `a[3]`, which
        // comes after the base `a` of the indexed `a[3]`.
        assert_eq!(compare_segments("a%5B3%5D", "a[3]"), Ordering::Greater);
        assert_eq!(compare_segments("a%5B3%5D", "a[2]"), Ordering::Greater);
        // A byte outside ASCII decodes before comparing: `%C3%A9` is `e` acute.
        assert_eq!(compare_segments("%C3%A9", "z"), Ordering::Greater);
        // A malformed escape is kept as written.
        assert_eq!(compare_segments("a%zz", "a%zz"), Ordering::Equal);
        assert_eq!(compare_segments("a%", "a%"), Ordering::Equal);
    }

    #[test]
    fn indices_of_any_size_compare_by_value_without_overflow() {
        let big = "x[340282366920938463463374607431768211456]"; // 2^128
        let bigger = "x[340282366920938463463374607431768211457]";
        let huge = "x[99999999999999999999999999999999999999999999999999]";
        assert_eq!(compare_segments(big, bigger), Ordering::Less);
        assert_eq!(compare_segments(bigger, huge), Ordering::Less);
        assert_eq!(compare_segments(huge, "x[7]"), Ordering::Greater);
    }

    #[test]
    fn equal_values_break_the_tie_on_the_raw_spelling() {
        assert_eq!(compare_segments("a[01]", "a[1]"), "a[01]".cmp("a[1]"));
        assert_eq!(compare_segments("a[1]", "a[1]"), Ordering::Equal);
        assert_eq!(compare_paths("a/b", "a/b"), Ordering::Equal);
        // Zero is the empty digit string after trimming: `[0]` and `[00]` are the same value.
        assert_eq!(compare_digits("0", "00"), Ordering::Equal);
        assert_eq!(compare_digits("0", "1"), Ordering::Less);
    }

    #[test]
    fn the_order_is_total_and_consistent_on_a_mixed_set() {
        let paths = [
            "a", "a[0]", "a[0][0]", "a[1]", "a[10]", "a[x]", "a%5F", "a_", "b", "a/b", "a[2]/b",
            "a[10]/b", "",
        ];
        for x in paths {
            for y in paths {
                assert_eq!(
                    compare_paths(x, y),
                    compare_paths(y, x).reverse(),
                    "{x} {y}"
                );
                for z in paths {
                    if compare_paths(x, y) != Ordering::Greater
                        && compare_paths(y, z) != Ordering::Greater
                    {
                        assert_ne!(compare_paths(x, z), Ordering::Greater, "{x} {y} {z}");
                    }
                }
            }
        }
    }
}
