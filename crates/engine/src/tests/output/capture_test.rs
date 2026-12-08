use super::*;

#[test]
fn wav_writer_never_overwrites_an_existing_file() {
    let path = std::env::temp_dir().join(format!("lune-wav-exists-{}.wav", std::process::id()));
    #[expect(clippy::disallowed_methods, reason = "test fixture in the temp dir")]
    std::fs::write(&path, b"precious music").unwrap();
    let spec = OutputSpec {
        rate: 48_000,
        channels: 2,
    };
    assert!(WavWriter::create(&path, spec).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"precious music");
    #[expect(clippy::disallowed_methods, reason = "removes the test's own file")]
    std::fs::remove_file(&path).unwrap();
}
