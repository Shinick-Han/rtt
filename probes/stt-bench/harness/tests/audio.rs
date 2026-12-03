use harness::audio::load_stream;
use hound::{SampleFormat, WavSpec, WavWriter};
use serde_json::json;
use std::fs;

#[test]
fn resamples_stereo_and_stitches_manifest_relative_clips() {
    let dir = std::env::temp_dir().join(format!("stt-bench-audio-{}", std::process::id()));
    fs::create_dir_all(dir.join("clips")).unwrap();
    let spec = WavSpec {
        channels: 2,
        sample_rate: 48000,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut wav = WavWriter::create(dir.join("clips/stereo.wav"), spec).unwrap();
    for i in 0..480i16 {
        wav.write_sample(1000 + 2 * i).unwrap();
        wav.write_sample(3000 + 2 * i).unwrap();
    }
    wav.finalize().unwrap();
    let path = dir.join("manifest.json");
    let manifest = json!({"name":"fixture","terms":["PR"],"turns":[
        {"id":"a","lang":"ko","file":"clips/stereo.wav","reference":"이번 PR"},
        {"id":"b","lang":"en","file":"clips/stereo.wav","pause_after_ms":30}
    ]});
    fs::write(&path, manifest.to_string()).unwrap();
    // 32 kHz also exercises interpolation between input frames.
    for hz in [16000, 24000, 32000] {
        let stream = load_stream(&path, hz).unwrap();
        assert_eq!(stream.sample_rate_hz, hz);
        assert_eq!(stream.name, "fixture");
        assert_eq!(stream.terms, ["PR"]);
        let spans: Vec<_> = stream
            .turns
            .iter()
            .map(|t| (t.start_ms, t.end_ms))
            .collect();
        assert_eq!(spans, [(0, 10), (1210, 1220)]);
        assert_eq!(stream.turns[0].reference.as_deref(), Some("이번 PR"));
        assert!(stream.turns[1].reference.is_none());
        let at = |ms: usize| ms * hz as usize / 1000;
        assert_eq!(stream.pcm.len(), at(3250));
        assert_eq!(stream.pcm[0], 2000);
        assert_eq!(stream.pcm[1], 2000 + (96000 / hz) as i16);
        assert!(stream.pcm[at(10)..at(1210)].iter().all(|&s| s == 0));
        assert_eq!(&stream.pcm[at(1210)..at(1220)], &stream.pcm[..at(10)]);
        assert!(stream.pcm[at(1220)..].iter().all(|&s| s == 0));
    }
    fs::write(&path, r#"{"name":"empty","turns":[]}"#).unwrap();
    assert!(
        load_stream(&path, 16000)
            .err()
            .unwrap()
            .contains("at least one turn")
    );
    fs::write(&path, manifest.to_string()).unwrap();
    fs::remove_file(dir.join("clips/stereo.wav")).unwrap();
    assert!(
        load_stream(&path, 16000)
            .err()
            .unwrap()
            .contains("stereo.wav")
    );
    fs::remove_dir_all(dir).unwrap();
}
