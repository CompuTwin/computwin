use std::path::Path;

/// Serialize a local path using the pinned FileUri grammar. The URL crate's
/// path serializer leaves some characters (including []^|) unescaped which
/// that grammar excludes. Preserve its existing escapes and encode remaining
/// disallowed bytes before constructing any generated contract records.
pub(crate) fn encode(path: &Path) -> Result<String, ()> {
    let url = url::Url::from_file_path(path).map_err(|_| ())?;
    let mut encoded = String::with_capacity(url.as_str().len());
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for byte in url.as_str().bytes() {
        if byte.is_ascii_alphanumeric() || b"._~!$&'()*+,;=:@/-%".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    crate::generated::RtCommonFileUri::try_from(encoded)
        .map(String::from)
        .map_err(|_| ())
}
