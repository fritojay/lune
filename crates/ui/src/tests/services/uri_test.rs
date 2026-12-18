use proptest::prelude::*;

use super::*;

fn percent_decoded(encoded: &str) -> Vec<u8> {
    let bytes = encoded.as_bytes();
    let mut decoded = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap();
            decoded.push(u8::from_str_radix(hex, 16).unwrap());
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    decoded
}

proptest! {
    #[test]
    fn encoded_bytes_hold_only_uri_characters_and_decode_back(
        bytes in prop::collection::vec(any::<u8>(), 0..64),
    ) {
        let encoded = percent_encoded(&bytes);
        prop_assert!(encoded.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~/%".contains(&b)));
        prop_assert_eq!(percent_decoded(&encoded), bytes);
    }
}

#[test]
fn a_file_uri_encodes_every_byte_of_the_path() {
    for (path, uri) in [
        (&b"/music/a.flac"[..], "file:///music/a.flac"),
        (
            "/music/Zoë Smith/c#/100%?.flac".as_bytes(),
            "file:///music/Zo%C3%AB%20Smith/c%23/100%25%3F.flac",
        ),
        (b"/music/\xff.mp3", "file:///music/%FF.mp3"),
    ] {
        assert_eq!(file_uri(path), uri);
    }
}
