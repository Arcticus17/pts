pub mod capture;
pub mod engine;
pub mod installer;
pub mod session;
pub mod vad;
pub mod wav;

pub use capture::{AudioChunk, MicCaptureGuard, MicDeviceInfo, list_mic_devices};
pub use engine::{
    AsrConfig, AsrEngine, AsrEngineStatus, OpenAiWhisperEngine, SenseVoiceLocalEngine,
    build_multipart_audio_body, clean_sensevoice_output, inspect_asr_status,
    parse_sherpa_batch_stdout, parse_sherpa_stdout, parse_sherpa_streams, resolve_asr_engine,
};
pub use installer::{
    InstallMirror, InstallOutcome, InstallProgress, SherpaReleaseAsset, extract_sherpa_runner,
    github_download_candidate_urls, install_sensevoice_bundle, model_file_candidate_urls,
    select_sherpa_win_x64_asset,
};
pub use session::{
    MicTestResult, RecordedAudioSegment, RetranscribeReport, VoiceRecorder, VoiceRecordingOutcome,
    VoiceTelemetry, count_recorded_audio_segments, load_recorded_audio_segments,
    retranscribe_audio_dir, run_mic_probe,
};
pub use vad::{AudioSegment, VadConfig, VoiceActivityDetector, compute_rms, compute_zcr};
pub use wav::{ASR_SAMPLE_RATE, decode_wav_pcm16, encode_wav_pcm16, write_wav_pcm16};

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;

    use super::{
        ASR_SAMPLE_RATE, InstallMirror, RecordedAudioSegment, VadConfig, VoiceActivityDetector,
        build_multipart_audio_body, clean_sensevoice_output, count_recorded_audio_segments,
        decode_wav_pcm16, encode_wav_pcm16, github_download_candidate_urls,
        install_sensevoice_bundle, load_recorded_audio_segments, model_file_candidate_urls,
        parse_sherpa_batch_stdout, parse_sherpa_stdout, select_sherpa_win_x64_asset,
    };

    fn sine_wave(freq_hz: f32, duration_ms: u64, amplitude: f32) -> Vec<i16> {
        let count = (ASR_SAMPLE_RATE as u64 * duration_ms / 1000) as usize;
        (0..count)
            .map(|i| {
                let t = i as f32 / ASR_SAMPLE_RATE as f32;
                let v = (2.0 * std::f32::consts::PI * freq_hz * t).sin() * amplitude * 32767.0;
                v.clamp(-32767.0, 32767.0) as i16
            })
            .collect()
    }

    #[test]
    fn wav_encode_and_decode_roundtrip_is_exact() {
        let samples = sine_wave(440.0, 100, 0.4);
        let bytes = encode_wav_pcm16(&samples, ASR_SAMPLE_RATE);
        let (rate, decoded) = decode_wav_pcm16(&bytes).expect("decode wav");
        assert_eq!(rate, ASR_SAMPLE_RATE);
        assert_eq!(decoded, samples);
    }

    #[test]
    fn vad_segments_sustained_speech_and_rejects_short_keyboard_clicks() {
        let mut vad = VoiceActivityDetector::new(VadConfig::default());
        let mut t_ms = 0u64;
        let mut emitted = Vec::new();

        // 400 ms silence
        let silence_40 = vec![0i16; 640];
        for _ in 0..10 {
            t_ms += 40;
            emitted.extend(vad.push_chunk(&silence_40, t_ms));
        }
        assert!(emitted.is_empty());

        // Single 20 ms high-energy keyboard click (1 frame < trigger_frames=4) -> must be ignored.
        let mut click = vec![0i16; 640];
        for s in click.iter_mut().take(320) {
            *s = 12_000;
        }
        t_ms += 40;
        emitted.extend(vad.push_chunk(&click, t_ms));
        for _ in 0..5 {
            t_ms += 40;
            emitted.extend(vad.push_chunk(&silence_40, t_ms));
        }
        assert!(emitted.is_empty(), "short key click should not trigger VAD");

        // 800 ms voiced 300 Hz tone (ZCR ~ 0.037, well inside human speech range).
        let speech_40 = sine_wave(300.0, 40, 0.25);
        for _ in 0..20 {
            t_ms += 40;
            emitted.extend(vad.push_chunk(&speech_40, t_ms));
        }
        assert!(vad.is_speaking());

        // 800 ms trailing silence (> 600 ms hangover) closes utterance.
        for _ in 0..20 {
            t_ms += 40;
            emitted.extend(vad.push_chunk(&silence_40, t_ms));
        }
        assert_eq!(emitted.len(), 1);
        assert!(!vad.is_speaking());
        assert!(emitted[0].end_ms > emitted[0].start_ms + 700);
        assert!(emitted[0].samples.len() >= (ASR_SAMPLE_RATE as usize * 700 / 1000));
    }

    #[test]
    fn sensevoice_cleaner_and_sherpa_stdout_parser_strip_tags() {
        let raw = "<|zh|><|NEUTRAL|><|Speech|><|woitn|>把大于500的单元格标红";
        assert_eq!(clean_sensevoice_output(raw), "把大于500的单元格标红");

        let sherpa_out = "\
----
seg-01.wav
{\"text\": \"<|zh|><|HAPPY|><|Speech|>点击发送之前先暂停让我确认\", \"timestamps\": []}
Elapsed seconds: 0.12
";
        assert_eq!(
            parse_sherpa_stdout(sherpa_out),
            "点击发送之前先暂停让我确认"
        );
    }

    #[test]
    fn multipart_audio_body_contains_model_language_and_wav() {
        let body = build_multipart_audio_body(
            "BOUND",
            "FunAudioLLM/SenseVoiceSmall",
            Some("zh"),
            "seg-01.wav",
            b"RIFF_TEST",
        );
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("name=\"model\"\r\n\r\nFunAudioLLM/SenseVoiceSmall"));
        assert!(text.contains("name=\"language\"\r\n\r\nzh"));
        assert!(text.contains("filename=\"seg-01.wav\""));
        assert!(text.contains("RIFF_TEST"));
        assert!(text.ends_with("--BOUND--\r\n"));
    }

    #[test]
    fn sherpa_batch_stdout_parser_maps_multiple_wavs_accurately() {
        let files = vec![
            PathBuf::from(r"D:\PTS\skill-1\assets\audio\seg-01.wav"),
            PathBuf::from(r"D:\PTS\skill-1\assets\audio\seg-02.wav"),
            PathBuf::from(r"D:\PTS\skill-1\assets\audio\seg-03.wav"),
        ];
        let stdout = "\
num threads: 4
----
D:\\PTS\\skill-1\\assets\\audio\\seg-01.wav
{\"text\": \"<|zh|><|NEUTRAL|><|Speech|><|withitn|>第一步打开月度报表\", \"timestamps\": []}
----
D:\\PTS\\skill-1\\assets\\audio\\seg-02.wav
{\"text\": \"<|zh|><|NEUTRAL|><|Speech|>\", \"timestamps\": []}
----
D:\\PTS\\skill-1\\assets\\audio\\seg-03.wav
{\"text\": \"<|zh|><|HAPPY|><|Speech|>点发送前先暂停确认\", \"timestamps\": []}
----
Elapsed seconds: 0.41
";
        let out = parse_sherpa_batch_stdout(stdout, &files);
        assert_eq!(
            out,
            vec![
                "第一步打开月度报表".to_string(),
                "".to_string(),
                "点发送前先暂停确认".to_string()
            ]
        );

        // Real sherpa-onnx v2.0.3 layout: JSON lines on stdout, filenames & timing on stderr!
        let v2_stdout = "\
{\"lang\": \"<|zh|>\", \"event\": \"<|Speech|>\", \"text\": \"打开这个窗口\"}
{\"lang\": \"<|zh|>\", \"event\": \"<|nospeech|>\", \"text\": \".\"}
{\"lang\": \"<|zh|>\", \"event\": \"<|Speech|>\", \"text\": \"这里输入内容后先别急着发送\"}
";
        let v2_stderr = "\
Creating recognizer ...
Done!
seg-01.wav
----
seg-02.wav
----
seg-03.wav
----
Elapsed seconds: 0.14 s
";
        let v2_out = super::parse_sherpa_streams(v2_stdout, v2_stderr, &files);
        assert_eq!(
            v2_out,
            vec![
                "打开这个窗口".to_string(),
                "".to_string(),
                "这里输入内容后先别急着发送".to_string()
            ]
        );
    }

    #[test]
    fn installer_selects_lightweight_shared_no_tts_win_x64_asset_and_orders_mirrors() {
        let release_json = r#"{
            "tag_name": "v2.0.3",
            "assets": [
                {"name": "sherpa-onnx-v2.0.3-win-x64-jni.tar.bz2", "size": 12000000, "browser_download_url": "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/sherpa-onnx-v2.0.3-win-x64-jni.tar.bz2"},
                {"name": "sherpa-onnx-v2.0.3-win-x64-shared-MT-Release-no-tts.tar.bz2", "size": 18400000, "browser_download_url": "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/sherpa-onnx-v2.0.3-win-x64-shared-MT-Release-no-tts.tar.bz2"},
                {"name": "sherpa-onnx-v2.0.3-win-x64-static-MD-Release-no-tts.tar.bz2", "size": 240000000, "browser_download_url": "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/sherpa-onnx-v2.0.3-win-x64-static-MD-Release-no-tts.tar.bz2"},
                {"name": "sherpa-onnx-v2.0.3-win-x64-shared-MT-Release-no-tts-lib.tar.bz2", "size": 8500000, "browser_download_url": "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/sherpa-onnx-v2.0.3-win-x64-shared-MT-Release-no-tts-lib.tar.bz2"}
            ]
        }"#;

        let asset = select_sherpa_win_x64_asset(release_json).expect("select win-x64 asset");
        assert_eq!(
            asset.name,
            "sherpa-onnx-v2.0.3-win-x64-shared-MT-Release-no-tts.tar.bz2"
        );
        assert_eq!(asset.expected_size, 18_400_000);
        assert!(asset.url.contains("shared-MT-Release-no-tts"));

        let cn_model = model_file_candidate_urls("model.int8.onnx", InstallMirror::CnMirror);
        assert!(cn_model[0].starts_with("https://hf-mirror.com/"));
        let off_model = model_file_candidate_urls("model.int8.onnx", InstallMirror::Official);
        assert!(off_model[0].starts_with("https://huggingface.co/"));

        let cn_runner = github_download_candidate_urls(&asset.url, InstallMirror::CnMirror);
        assert!(cn_runner[0].starts_with("https://gh-proxy.com/"));
        assert!(cn_runner.last().unwrap().starts_with("https://github.com/"));
    }

    #[test]
    fn installer_skips_when_already_installed_and_manifest_roundtrips() {
        use std::io::Write;

        let tmp = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("pts-asr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let model_dir = tmp.join("models/sense-voice");
        let asr_dir = tmp.join("asr");
        let audio_dir = tmp.join("audio");
        std::fs::create_dir_all(&model_dir).unwrap();
        std::fs::create_dir_all(&asr_dir).unwrap();
        std::fs::create_dir_all(&audio_dir).unwrap();

        // Populate valid-sized placeholder files using set_len so the test is instant & offline.
        std::fs::File::create(model_dir.join("tokens.txt"))
            .unwrap()
            .set_len(8192)
            .unwrap();
        std::fs::File::create(model_dir.join("model.int8.onnx"))
            .unwrap()
            .set_len(210 * 1024 * 1024)
            .unwrap();
        let mut exe = std::fs::File::create(asr_dir.join("sherpa-onnx-offline.exe")).unwrap();
        exe.write_all(b"MZ").unwrap();
        exe.set_len(64 * 1024).unwrap();

        let cancel = AtomicBool::new(false);
        let mut saw_completed = false;
        let outcome = install_sensevoice_bundle(
            &model_dir,
            &asr_dir,
            InstallMirror::CnMirror,
            &cancel,
            |p| {
                if p.stage == "completed" && p.done {
                    saw_completed = true;
                }
            },
        )
        .expect("already-installed bundle should succeed offline");
        assert!(saw_completed);
        assert!(!outcome.downloaded_model);
        assert!(!outcome.downloaded_runner);

        let manifest = vec![
            RecordedAudioSegment {
                index: 1,
                start_ms: 500,
                end_ms: 2100,
                file: "seg-01.wav".into(),
            },
            RecordedAudioSegment {
                index: 2,
                start_ms: 3400,
                end_ms: 5200,
                file: "seg-02.wav".into(),
            },
        ];
        std::fs::write(
            audio_dir.join("segments.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
        assert_eq!(count_recorded_audio_segments(&audio_dir), 2);
        assert_eq!(load_recorded_audio_segments(&audio_dir), manifest);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
