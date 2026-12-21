//! A byte key whose bytewise order is the natural path order (RT-ARCH-1035,
//! `fabric_model::path_order::compare_paths`), so a file that lists parts in that order can be
//! sorted by the external sort, which compares bytes (RT-ARCH-1030).
//!
//! Per segment: the decoded base name (terminated), the index groups (each a marker, the length
//! of its digits without leading zeros, the digits; then an end marker), and the raw spelling as
//! the tie-break (terminated). Bytes 0 and 1 inside a name are escaped so a terminator is the
//! smallest continuation: a prefix path comes first, a segment without an index before one with.

/// The key of a path in natural path order.
pub(crate) fn natural_key(path: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(path.len() * 2);
    for segment in path.split('/') {
        let (base, indices) = split_indices(segment);
        push_escaped(&mut key, &decoded(base));
        for digits in indices {
            let digits = digits.trim_start_matches('0');
            key.push(2);
            key.extend_from_slice(&(digits.len() as u32).to_be_bytes());
            key.extend_from_slice(digits.as_bytes());
        }
        key.push(1);
        push_escaped(&mut key, segment.as_bytes());
    }
    key
}

/// The bytes escaped (`0` and `1` get a lead `0`), then the terminator `0 0`.
fn push_escaped(key: &mut Vec<u8>, bytes: &[u8]) {
    for byte in bytes {
        match byte {
            0 => key.extend_from_slice(&[0, 1]),
            1 => key.extend_from_slice(&[0, 2]),
            other => key.push(*other),
        }
    }
    key.extend_from_slice(&[0, 0]);
}

/// The base name of a segment and its index groups, read from the end.
fn split_indices(segment: &str) -> (&str, Vec<&str>) {
    let mut base = segment;
    let mut indices = Vec::new();
    while let Some((rest, at)) = base
        .strip_suffix(']')
        .and_then(|rest| rest.rfind('[').map(|at| (rest, at)))
    {
        let digits = &rest[at + 1..];
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            break;
        }
        indices.push(digits);
        base = &rest[..at];
    }
    indices.reverse();
    (base, indices)
}

/// A base name with its percent-escapes decoded.
fn decoded(base: &str) -> Vec<u8> {
    let bytes = base.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |byte: u8| (byte as char).to_digit(16);
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[at + 1]), hex(bytes[at + 2])) {
                out.push((high * 16 + low) as u8);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::path_order::compare_paths;

    #[test]
    fn the_bytewise_order_of_keys_is_the_natural_path_order() {
        let mut paths = Vec::new();
        for a in [
            "a", "a[1]", "a[10]", "a[2]", "a[01]", "a[1][0]", "b", "a%5F", "a_", "a[x]",
        ] {
            paths.push(a.to_owned());
            for b in ["", "/x", "/x[2]", "/x[10]", "/y/z", "/racks[9]/q"] {
                paths.push(format!("{a}{b}"));
                paths.push(format!("p/{a}{b}"));
            }
        }
        paths.push("rows[10]/x".to_owned());
        paths.push("rows[2]/x".to_owned());
        paths.push("rows[100]".to_owned());
        paths.push("rows".to_owned());
        paths.push("rows[2][3]".to_owned());
        paths.push("rows[2]/[3]".to_owned());
        for left in &paths {
            for right in &paths {
                assert_eq!(
                    natural_key(left).cmp(&natural_key(right)),
                    compare_paths(left, right),
                    "{left} against {right}"
                );
            }
        }
    }
}
