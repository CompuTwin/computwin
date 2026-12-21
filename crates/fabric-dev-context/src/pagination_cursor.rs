//! Fixed-size authenticated continuations, private to one live pager.

use super::PageError;
use hmac::{Hmac, Mac};
use rand::{rngs::OsRng, RngCore};
use sha2::Sha256;

const PREFIX: &str = "ct1.";
pub(super) const PAYLOAD_PREFIX: &str = "ca1.";
const DOMAIN: &[u8] = b"computwin-development-page-v1\0";
pub(super) const ENCODED_LEN: usize = PREFIX.len() + 72 * 2;
pub(super) struct Signer([u8; 32]);

impl Signer {
    pub(super) fn new() -> Result<Self, PageError> {
        let mut key = [0u8; 32];
        OsRng
            .try_fill_bytes(&mut key)
            .map_err(|e| PageError::Entropy(e.to_string()))?;
        Ok(Self(key))
    }
    fn mac(&self, payload: &[u8]) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.0).expect("fixed HMAC key length");
        mac.update(DOMAIN);
        mac.update(payload);
        mac
    }
    pub(super) fn seal(&self, offset: usize, binding: &[u8; 32]) -> String {
        let mut bytes = [0u8; 72];
        bytes[..8].copy_from_slice(&(offset as u64).to_be_bytes());
        bytes[8..40].copy_from_slice(binding);
        let tag = self.mac(&bytes[..40]).finalize().into_bytes();
        bytes[40..].copy_from_slice(&tag);
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(ENCODED_LEN);
        out.push_str(PREFIX);
        for byte in bytes {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 15) as usize] as char);
        }
        out
    }
    /// A continuation that names a position by an opaque payload (an address), not an offset:
    /// `ca1.` and the hex of `binding || payload || tag`. Process-private like every cursor.
    pub(super) fn seal_payload(&self, payload: &[u8], binding: &[u8; 32]) -> String {
        let mut bytes = Vec::with_capacity(32 + payload.len() + 32);
        bytes.extend_from_slice(binding);
        bytes.extend_from_slice(payload);
        let tag = self.mac(&bytes).finalize().into_bytes();
        bytes.extend_from_slice(&tag);
        let mut out = String::with_capacity(PAYLOAD_PREFIX.len() + bytes.len() * 2);
        out.push_str(PAYLOAD_PREFIX);
        for byte in bytes {
            use std::fmt::Write;
            write!(&mut out, "{byte:02x}").expect("writing to a string");
        }
        out
    }

    pub(super) fn open_payload(
        &self,
        token: &str,
        binding: &[u8; 32],
    ) -> Result<Vec<u8>, PageError> {
        let hex = token
            .strip_prefix(PAYLOAD_PREFIX)
            .ok_or(PageError::InvalidCursor)?;
        if hex.len() % 2 != 0 || hex.len() < 2 * (32 + 32) {
            return Err(PageError::InvalidCursor);
        }
        let nibble = |b: u8| match b {
            b'0'..=b'9' => Ok(b - b'0'),
            b'a'..=b'f' => Ok(b - b'a' + 10),
            _ => Err(PageError::InvalidCursor),
        };
        let mut bytes = Vec::with_capacity(hex.len() / 2);
        for pair in hex.as_bytes().chunks_exact(2) {
            bytes.push((nibble(pair[0])? << 4) | nibble(pair[1])?);
        }
        let (body, tag) = bytes.split_at(bytes.len() - 32);
        self.mac(body)
            .verify_slice(tag)
            .map_err(|_| PageError::InvalidCursor)?;
        if &body[..32] != binding {
            return Err(PageError::InvalidCursor);
        }
        Ok(body[32..].to_vec())
    }

    pub(super) fn open(
        &self,
        token: &str,
        binding: &[u8; 32],
        total: usize,
    ) -> Result<usize, PageError> {
        if token.len() != ENCODED_LEN || !token.starts_with(PREFIX) {
            return Err(PageError::InvalidCursor);
        }
        let nibble = |b: u8| match b {
            b'0'..=b'9' => Ok(b - b'0'),
            b'a'..=b'f' => Ok(b - b'a' + 10),
            _ => Err(PageError::InvalidCursor),
        };
        let mut bytes = [0u8; 72];
        for (out, pair) in bytes
            .iter_mut()
            .zip(token.as_bytes()[PREFIX.len()..].chunks_exact(2))
        {
            *out = (nibble(pair[0])? << 4) | nibble(pair[1])?;
        }
        self.mac(&bytes[..40])
            .verify_slice(&bytes[40..])
            .map_err(|_| PageError::InvalidCursor)?;
        if &bytes[8..40] != binding {
            return Err(PageError::InvalidCursor);
        }
        let offset = u64::from_be_bytes(bytes[..8].try_into().expect("fixed offset width"));
        let offset = usize::try_from(offset).map_err(|_| PageError::InvalidCursor)?;
        if offset == 0 || offset >= total {
            return Err(PageError::InvalidCursor);
        }
        Ok(offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_one_cursor_format_is_read_and_another_tag_or_authentication_domain_is_rejected() {
        let signer = Signer([7; 32]);
        let binding = [3; 32];
        let current = signer.seal(1, &binding);
        assert!(current.starts_with("ct1."));
        assert_eq!(signer.open(&current, &binding, 3).unwrap(), 1);

        let mut payload = [0u8; 40];
        payload[..8].copy_from_slice(&1u64.to_be_bytes());
        payload[8..].copy_from_slice(&binding);
        let mut other_domain = Hmac::<Sha256>::new_from_slice(&[7; 32]).unwrap();
        other_domain.update(b"computwin-development-page-v2\0");
        other_domain.update(&payload);
        let mut forged = String::from("ct1.");
        for byte in payload
            .iter()
            .chain(other_domain.finalize().into_bytes().iter())
        {
            use std::fmt::Write;
            write!(&mut forged, "{byte:02x}").unwrap();
        }
        assert!(matches!(
            signer.open(&forged, &binding, 3),
            Err(PageError::InvalidCursor)
        ));
        let retagged = format!("ct2.{}", &current[4..]);
        assert!(matches!(
            signer.open(&retagged, &binding, 3),
            Err(PageError::InvalidCursor)
        ));
    }
    #[test]
    fn authenticated_offsets_must_still_make_progress_and_name_remaining_records() {
        let signer = Signer([7; 32]);
        let binding = [3; 32];
        for offset in [0, 3, usize::MAX] {
            assert!(matches!(
                signer.open(&signer.seal(offset, &binding), &binding, 3),
                Err(PageError::InvalidCursor)
            ));
        }
        let token = signer.seal(1, &binding);
        assert_eq!(token.len(), ENCODED_LEN);
        assert_eq!(signer.open(&token, &binding, 3).unwrap(), 1);
        for i in PREFIX.len()..token.len() {
            let mut changed = token.clone().into_bytes();
            changed[i] = if changed[i] == b'0' { b'1' } else { b'0' };
            assert!(matches!(
                signer.open(std::str::from_utf8(&changed).unwrap(), &binding, 3),
                Err(PageError::InvalidCursor)
            ));
        }
    }
}
