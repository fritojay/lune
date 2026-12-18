/// A `file://` URI for a path given as its bytes.
pub fn file_uri(path: &[u8]) -> String {
    format!("file://{}", percent_encoded(path))
}

/// `bytes` with every byte but `/` and RFC 3986's unreserved characters
/// written as `%XX`.
fn percent_encoded(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut encoded = String::with_capacity(bytes.len());
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            // Writing to a String can't fail.
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

#[cfg(test)]
#[path = "../tests/services/uri_test.rs"]
mod tests;
