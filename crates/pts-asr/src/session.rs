use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use pts_core::{PtsError, SpeechSegment};
use serde::{Deserialize, Serialize};

use crate::capture::MicCaptureGuard;
use crate::engine::{AsrConfig, AsrEngine, resolve_asr_engine};
use crate::vad::{AudioSegment, VadConfig, VoiceActivityDetector, compute_rms};
use crate::wav::{ASR_SAMPLE_RATE, write_wav_pcm16};

/// Metadata persisted under `assets/audio/segments.json` so audio clips recorded before
/// SenseVoice installation can be batch-transcribed retroactively with exact timeline bounds.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecordedAudioSegment {
    pub index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub file: String,
}

/// Result returned after retroactively batch-transcribing a skill's `assets/audio/` directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetranscribeReport {
    pub backend: String,
    pub total_segments: usize,
    pub transcribed_count: usize,
    pub speech: Vec<SpeechSegment>,
}

/// Counts recorded `.wav` speech slices inside `audio_dir`.
pub fn count_recorded_audio_segments(audio_dir: &Path) -> usize {
    if !audio_dir.is_dir() {
        return 0;
    }
    let manifest = audio_dir.join("segments.json");
    if let Ok(raw) = fs::read_to_string(&manifest) {
        if let Ok(list) = serde_json::from_str::<Vec<RecordedAudioSegment>>(&raw) {
            return list.len();
        }
    }
    fs::read_dir(audio_dir)
        .ok()
        .map(|rd| {
            rd.flatten()
                .filter(|e| {
                    e.path()
                        .extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
                })
                .count()
        })
        .unwrap_or(0)
}

/// Loads saved audio segment timing metadata, falling back to sorted `.wav` files for older recordings.
pub fn load_recorded_audio_segments(audio_dir: &Path) -> Vec<RecordedAudioSegment> {
    let manifest = audio_dir.join("segments.json");
    if let Ok(raw) = fs::read_to_string(&manifest) {
        if let Ok(list) = serde_json::from_str::<Vec<RecordedAudioSegment>>(&raw) {
            if !list.is_empty() {
                return list;
            }
        }
    }
    let mut files: Vec<String> = fs::read_dir(audio_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
            {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_string())
            } else {
                None
            }
        })
        .collect();
    files.sort();
    files
        .into_iter()
        .enumerate()
        .map(|(i, file)| {
            let start_ms = (i as u64) * 2000;
            RecordedAudioSegment {
                index: i + 1,
                start_ms,
                end_ms: start_ms + 1800,
                file,
            }
        })
        .collect()
}

/// Batch-transcribes all saved `.wav` slices inside `audio_dir` using the resolved ASR engine.
pub fn retranscribe_audio_dir(
    audio_dir: &Path,
    asr_cfg: &AsrConfig,
) -> Result<RetranscribeReport, PtsError> {
    let manifest = load_recorded_audio_segments(audio_dir);
    if manifest.is_empty() {
        return Err(PtsError::InvalidArgument(
            "该技能目录下没有已录制的语音切片（assets/audio/*.wav）".into(),
        ));
    }
    let engine = resolve_asr_engine(asr_cfg).ok_or_else(|| {
        PtsError::InvalidArgument(
            "未检测到可用的语音识别引擎：请在「模型与目录配置」点击一键安装 SenseVoice 离线模型，或配置 ASR 接口".into(),
        )
    })?;

    let mut existing: Vec<(RecordedAudioSegment, PathBuf)> = Vec::new();
    for item in manifest {
        let p = audio_dir.join(&item.file);
        if p.is_file() {
            existing.push((item, p));
        }
    }
    if existing.is_empty() {
        return Err(PtsError::InvalidArgument(
            "语音切片文件不存在或已被移除".into(),
        ));
    }

    let wav_paths: Vec<PathBuf> = existing.iter().map(|(_, p)| p.clone()).collect();
    let texts = engine.transcribe_batch(&wav_paths)?;

    let mut speech = Vec::new();
    for ((meta, _), text) in existing.into_iter().zip(texts.into_iter()) {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            speech.push(SpeechSegment {
                start_ms: meta.start_ms,
                end_ms: meta.end_ms,
                text: trimmed.to_string(),
            });
        }
    }

    Ok(RetranscribeReport {
        backend: engine.name().to_string(),
        total_segments: wav_paths.len(),
        transcribed_count: speech.len(),
        speech,
    })
}

/// Shared lock-free telemetry read by the Studio UI & HUD pill while recording.
#[derive(Debug, Default)]
pub struct VoiceTelemetry {
    /// Scaled RMS audio level (`0..=1000`, divide by 1000.0 for `0.0..=1.0`).
    rms_milli: AtomicU32,
    speaking: AtomicBool,
    segments_detected: AtomicUsize,
    segments_transcribed: AtomicUsize,
}

impl VoiceTelemetry {
    pub fn rms(&self) -> f32 {
        self.rms_milli.load(Ordering::Relaxed) as f32 / 1000.0
    }

    pub fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::Relaxed)
    }

    pub fn segments_detected(&self) -> usize {
        self.segments_detected.load(Ordering::Relaxed)
    }

    pub fn segments_transcribed(&self) -> usize {
        self.segments_transcribed.load(Ordering::Relaxed)
    }
}

/// Summary returned when `VoiceRecorder::stop()` finishes draining & transcribing.
#[derive(Debug, Clone)]
pub struct VoiceRecordingOutcome {
    pub backend: String,
    pub segments_detected: usize,
    pub speech: Vec<SpeechSegment>,
    pub warnings: Vec<String>,
    pub peak_rms: f32,
    pub total_chunks: usize,
}

/// Result returned by `run_mic_probe` for the Studio Settings 2.5-second live microphone test.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MicTestResult {
    pub backend: String,
    pub peak_rms: f32,
    pub chunks_received: usize,
    pub segments_detected: usize,
    pub transcript: String,
    pub warning: Option<String>,
}

/// Trims leading and trailing near-silence from a full-session fallback PCM recording so
/// SenseVoice receives clean audio even when energy VAD thresholds weren't tripped.
fn trim_fallback_pcm(samples: &[i16], peak_rms: f32) -> (usize, usize) {
    let win = (ASR_SAMPLE_RATE as usize * 40) / 1000; // 40 ms
    if samples.len() <= win * 2 {
        return (0, samples.len());
    }
    let gate = (peak_rms * 0.16).max(0.0012);
    let mut first_win = None;
    let mut last_win = 0usize;
    let total_wins = samples.len() / win;
    for w in 0..total_wins {
        let slice = &samples[w * win..(w + 1) * win];
        if compute_rms(slice) >= gate {
            if first_win.is_none() {
                first_win = Some(w);
            }
            last_win = w;
        }
    }
    let Some(start_w) = first_win else {
        return (0, samples.len());
    };
    let pad = 6usize; // 240 ms pad on both ends
    let s = start_w.saturating_sub(pad) * win;
    let e = ((last_win + 1 + pad) * win).min(samples.len());
    (s, e)
}

/// Runs a short live microphone + optional SenseVoice transcription test (`duration_ms`, e.g. 2500ms).
pub fn run_mic_probe(
    duration_ms: u64,
    temp_dir: PathBuf,
    asr_cfg: &AsrConfig,
) -> Result<MicTestResult, PtsError> {
    let origin = Instant::now();
    let rec = VoiceRecorder::start(origin, temp_dir.clone(), asr_cfg, VadConfig::default())?;
    thread::sleep(Duration::from_millis(duration_ms.clamp(500, 8_000)));
    let outcome = rec.stop();
    let _ = fs::remove_dir_all(&temp_dir);

    let transcript = outcome
        .speech
        .iter()
        .map(|s| s.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let warning = if !outcome.warnings.is_empty() {
        Some(outcome.warnings.join("；"))
    } else if outcome.chunks_received_zero() {
        Some("未收到音频数据，请检查 Windows 麦克风隐私权限".into())
    } else if outcome.peak_rms < 0.0015 {
        Some("麦克风音量为静音（peak < 0.15%），请切换正确的麦克风设备或检查麦克风静音开关".into())
    } else {
        None
    };

    Ok(MicTestResult {
        backend: outcome.backend,
        peak_rms: outcome.peak_rms,
        chunks_received: outcome.total_chunks,
        segments_detected: outcome.segments_detected,
        transcript,
        warning,
    })
}

impl VoiceRecordingOutcome {
    fn chunks_received_zero(&self) -> bool {
        self.total_chunks == 0
    }
}

/// Coordinates real-time Windows microphone capture, adaptive VAD segmentation, `.wav` writing,
/// and background offline/hybrid ASR transcription aligned to the recording's shared `Instant`.
pub struct VoiceRecorder {
    stop_flag: Arc<AtomicBool>,
    telemetry: Arc<VoiceTelemetry>,
    mic: Option<MicCaptureGuard>,
    worker: Option<JoinHandle<VoiceRecordingOutcome>>,
}

impl VoiceRecorder {
    /// Starts capturing audio aligned to `origin`, saving utterances under `audio_dir`.
    pub fn start(
        origin: Instant,
        audio_dir: PathBuf,
        asr_cfg: &AsrConfig,
        vad_cfg: VadConfig,
    ) -> Result<Self, PtsError> {
        let (mic, rx) = MicCaptureGuard::start_with_device(origin, asr_cfg.mic_device_index)?;
        let engine: Option<Box<dyn AsrEngine>> = resolve_asr_engine(asr_cfg);
        let backend_name = engine
            .as_ref()
            .map(|e| e.name().to_string())
            .unwrap_or_else(|| "audio_only".to_string());

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop_flag);
        let telemetry = Arc::new(VoiceTelemetry::default());
        let telemetry_bg = Arc::clone(&telemetry);

        let worker = thread::Builder::new()
            .name("pts-voice-vad-asr".into())
            .spawn(move || {
                const MAX_FALLBACK_SAMPLES: usize = (ASR_SAMPLE_RATE as usize) * 300; // 5 min (~9.6 MB)
                let mut vad = VoiceActivityDetector::new(vad_cfg);
                let mut raw_segments = Vec::new();
                let mut full_pcm: Vec<i16> = Vec::new();
                let mut first_chunk_start_ms: Option<u64> = None;
                let mut session_peak_rms: f32 = 0.0;
                let mut total_chunks: usize = 0;

                loop {
                    match rx.recv_timeout(Duration::from_millis(60)) {
                        Ok(chunk) => {
                            total_chunks += 1;
                            let chunk_rms = compute_rms(&chunk.samples);
                            session_peak_rms = session_peak_rms.max(chunk_rms);
                            if first_chunk_start_ms.is_none() {
                                let dur_ms = (chunk.samples.len() as u64 * 1000)
                                    / u64::from(ASR_SAMPLE_RATE);
                                first_chunk_start_ms = Some(chunk.end_ms.saturating_sub(dur_ms));
                            }
                            if full_pcm.len() + chunk.samples.len() <= MAX_FALLBACK_SAMPLES {
                                full_pcm.extend_from_slice(&chunk.samples);
                            }

                            let completed = vad.push_chunk(&chunk.samples, chunk.end_ms);
                            let rms_milli = (vad.last_rms().clamp(0.0, 1.0) * 1000.0).round() as u32;
                            telemetry_bg.rms_milli.store(rms_milli, Ordering::Relaxed);
                            telemetry_bg
                                .speaking
                                .store(vad.is_speaking(), Ordering::Relaxed);

                            for seg in completed {
                                telemetry_bg
                                    .segments_detected
                                    .fetch_add(1, Ordering::Relaxed);
                                raw_segments.push(seg);
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            if stop_bg.load(Ordering::SeqCst) {
                                break;
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }

                // Flush trailing speech if the user stopped right after speaking.
                if let Some(tail) = vad.flush(origin.elapsed().as_millis() as u64) {
                    telemetry_bg
                        .segments_detected
                        .fetch_add(1, Ordering::Relaxed);
                    raw_segments.push(tail);
                }

                // Fallback safety net: if energy VAD missed soft-spoken audio (e.g. quiet laptop mic
                // or Nahimic AGC), still save & send the trimmed recording to SenseVoice so its neural
                // speech detector can recover the narration instead of silently throwing it away.
                if raw_segments.is_empty()
                    && session_peak_rms >= 0.0015
                    && full_pcm.len() >= (ASR_SAMPLE_RATE as usize * 350 / 1000)
                {
                    let (trim_s, trim_e) = trim_fallback_pcm(&full_pcm, session_peak_rms);
                    let trimmed = full_pcm[trim_s..trim_e].to_vec();
                    if trimmed.len() >= (ASR_SAMPLE_RATE as usize * 250 / 1000) {
                        let base_ms = first_chunk_start_ms.unwrap_or(0);
                        let start_ms =
                            base_ms + (trim_s as u64 * 1000) / u64::from(ASR_SAMPLE_RATE);
                        let end_ms = base_ms + (trim_e as u64 * 1000) / u64::from(ASR_SAMPLE_RATE);
                        telemetry_bg
                            .segments_detected
                            .fetch_add(1, Ordering::Relaxed);
                        raw_segments.push(AudioSegment {
                            index: 1,
                            start_ms,
                            end_ms: end_ms.max(start_ms + 300),
                            samples: trimmed,
                            peak_rms: session_peak_rms,
                        });
                    }
                }

                telemetry_bg.rms_milli.store(0, Ordering::Relaxed);
                telemetry_bg.speaking.store(false, Ordering::Relaxed);

                let mut speech = Vec::new();
                let mut warnings = Vec::new();
                let mut saved_meta: Vec<RecordedAudioSegment> = Vec::new();
                let mut saved_paths: Vec<PathBuf> = Vec::new();

                for seg in &raw_segments {
                    let filename = format!("seg-{:02}.wav", seg.index);
                    let wav_path = audio_dir.join(&filename);
                    if let Err(e) = write_wav_pcm16(&wav_path, &seg.samples, ASR_SAMPLE_RATE) {
                        warnings.push(format!("写入音频切片失败 ({filename}): {e}"));
                        continue;
                    }
                    saved_meta.push(RecordedAudioSegment {
                        index: seg.index,
                        start_ms: seg.start_ms,
                        end_ms: seg.end_ms,
                        file: filename,
                    });
                    saved_paths.push(wav_path);
                }

                if !saved_meta.is_empty() {
                    if let Ok(json) = serde_json::to_string_pretty(&saved_meta) {
                        let _ = fs::write(audio_dir.join("segments.json"), json);
                    }
                }

                if let Some(eng) = engine.as_ref() {
                    if !saved_paths.is_empty() {
                        match eng.transcribe_batch(&saved_paths) {
                            Ok(texts) => {
                                for (meta, text) in saved_meta.iter().zip(texts.into_iter()) {
                                    let trimmed = text.trim();
                                    if !trimmed.is_empty() {
                                        telemetry_bg
                                            .segments_transcribed
                                            .fetch_add(1, Ordering::Relaxed);
                                        speech.push(SpeechSegment {
                                            start_ms: meta.start_ms,
                                            end_ms: meta.end_ms,
                                            text: trimmed.to_string(),
                                        });
                                    }
                                }
                            }
                            Err(batch_err) => {
                                warnings.push(format!(
                                    "批量语音转写失败，已回退逐段转写: {batch_err}"
                                ));
                                for (meta, wav_path) in saved_meta.iter().zip(saved_paths.iter()) {
                                    match eng.transcribe_wav(wav_path) {
                                        Ok(text) => {
                                            let trimmed = text.trim();
                                            if !trimmed.is_empty() {
                                                telemetry_bg
                                                    .segments_transcribed
                                                    .fetch_add(1, Ordering::Relaxed);
                                                speech.push(SpeechSegment {
                                                    start_ms: meta.start_ms,
                                                    end_ms: meta.end_ms,
                                                    text: trimmed.to_string(),
                                                });
                                            }
                                        }
                                        Err(e) => {
                                            warnings.push(format!(
                                                "语音转写失败 ({}): {e}",
                                                meta.file
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                VoiceRecordingOutcome {
                    backend: backend_name,
                    segments_detected: raw_segments.len(),
                    speech,
                    warnings,
                    peak_rms: session_peak_rms,
                    total_chunks,
                }
            })
            .map_err(|e| PtsError::CaptureFailed(format!("failed to spawn VAD worker: {e}")))?;

        Ok(Self {
            stop_flag,
            telemetry,
            mic: Some(mic),
            worker: Some(worker),
        })
    }

    pub fn telemetry(&self) -> Arc<VoiceTelemetry> {
        Arc::clone(&self.telemetry)
    }

    /// Stops microphone capture, flushes VAD, completes ASR transcription, and returns the segments.
    pub fn stop(mut self) -> VoiceRecordingOutcome {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(mut mic) = self.mic.take() {
            mic.stop();
        }
        match self.worker.take() {
            Some(handle) => handle.join().unwrap_or(VoiceRecordingOutcome {
                backend: "error".into(),
                segments_detected: 0,
                speech: Vec::new(),
                warnings: vec!["语音工作线程异常退出".into()],
                peak_rms: 0.0,
                total_chunks: 0,
            }),
            None => VoiceRecordingOutcome {
                backend: "stopped".into(),
                segments_detected: 0,
                speech: Vec::new(),
                warnings: Vec::new(),
                peak_rms: 0.0,
                total_chunks: 0,
            },
        }
    }
}
