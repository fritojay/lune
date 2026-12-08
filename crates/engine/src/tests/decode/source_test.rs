use super::*;
use crate::test_util::{TempDir, write_wav};

#[test]
fn a_file_with_a_rate_outside_the_supported_range_does_not_open() {
    let dir = TempDir::new();
    for rate in [999, 768_001, 4_294_967_291] {
        let path = dir.join(&format!("{rate}.wav"));
        write_wav(&path, rate, 2, 0, 100);
        // InvalidFormat (not Decode) shows the demuxer accepted the header.
        assert!(
            matches!(Source::open(&path), Err(EngineError::InvalidFormat { .. })),
            "{rate}"
        );
    }
}

/// The library keeps only tracks in `PLAYABLE_CODECS`, so each must have a
/// decoder here, and a codec added here should be added there.
#[test]
fn every_codec_the_library_keeps_has_a_decoder_and_no_other() {
    use symphonia::core::codecs::audio::well_known::*;
    let registry = symphonia::default::get_codecs();
    for codec in lune_core::PLAYABLE_CODECS {
        let ids: &[_] = match *codec {
            "mp3" => &[CODEC_ID_MP3],
            "flac" => &[CODEC_ID_FLAC],
            "aac" => &[CODEC_ID_AAC],
            "alac" => &[CODEC_ID_ALAC],
            "vorbis" => &[CODEC_ID_VORBIS],
            "wav" => &[CODEC_ID_PCM_S16LE, CODEC_ID_PCM_S24LE, CODEC_ID_PCM_F32LE],
            "aiff" => &[CODEC_ID_PCM_S16BE, CODEC_ID_PCM_S24BE],
            other => panic!("{other}: add its Symphonia codec here"),
        };
        for &id in ids {
            assert!(registry.get_audio_decoder(id).is_some(), "{codec}: {id:?}");
        }
    }
    for id in [CODEC_ID_OPUS, CODEC_ID_SPEEX] {
        assert!(registry.get_audio_decoder(id).is_none(), "{id:?}");
    }
}
