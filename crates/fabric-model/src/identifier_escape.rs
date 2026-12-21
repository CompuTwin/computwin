//! The one spelling of a terminal identifier inside a path.
//!
//! A fabric port path is `{device path}/{escaped terminal id}`. Every producer and
//! every checker that spells a terminal into a path uses this escape, so `/` never
//! occurs inside one segment and each identifier has exactly one spelling.

/// Append `value` to `out`, percent-escaping every byte outside `[A-Za-z0-9_$-]`.
pub fn escape_into(out: &mut String, value: &str) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'$' {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[usize::from(b >> 4)] as char);
            out.push(HEX[usize::from(b & 0xF)] as char);
        }
    }
}

/// Escape a single logical identifier for selector display.
pub fn escape(value: &str) -> String {
    let mut out = String::new();
    escape_into(&mut out, value);
    out
}
