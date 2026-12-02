use std::collections::VecDeque;

use crate::wav::ASR_SAMPLE_RATE;

/// A segmented speech utterance extracted by VAD with monotonic timeline bounds.
#[derive(Debug, Clone)]
pub struct AudioSegment {
    pub index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub samples: Vec<i16>,
    pub peak_rms: f32,
}

/// Configuration for the real-time adaptive Voice Activity Detector.
#[derive(Debug, Clone)]
pub struct VadConfig {
    /// Sample rate (default 16000 Hz).
    pub sample_rate: u32,
    /// Frame size in milliseconds (default 20 ms = 320 samples at 16 kHz).
    pub frame_ms: u32,
    /// Minimum absolute RMS (`0.0..=1.0`) to qualify as voice energy.
    pub min_speech_rms: f32,
    /// Required SNR multiplier over the adaptive background noise floor.
    pub noise_multiplier: f32,
    /// Consecutive speech frames required to trigger speech start (rejects single keyboard clicks).
    pub trigger_frames: usize,
    /// Silence hangover in milliseconds before closing an utterance.
    pub hangover_ms: u64,
    /// Pre-speech lookback buffer in milliseconds so initial syllables are preserved.
    pub pre_roll_ms: u64,
    /// Minimum utterance duration in milliseconds to emit (filters coughs/clicks).
    pub min_utterance_ms: u64,
    /// Maximum utterance duration in milliseconds before forced split for crisp alignment.
    pub max_utterance_ms: u64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            sample_rate: ASR_SAMPLE_RATE,
            frame_ms: 20,
            // Tuned for real Windows laptop/headset mics (normal indoor voice sits around 0.005..0.03).
            min_speech_rms: 0.005,
            noise_multiplier: 1.85,
            trigger_frames: 3, // 60ms sustained voice -> rejects sharp 20ms key clicks
            hangover_ms: 700,
            pre_roll_ms: 260,
            min_utterance_ms: 220,
            max_utterance_ms: 15_000,
        }
    }
}

/// Computes normalized RMS energy (`0.0..=1.0`) of PCM16 audio samples.
pub fn compute_rms(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples
        .iter()
        .map(|&s| {
            let n = f64::from(s) / 32768.0;
            n * n
        })
        .sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

/// Computes zero-crossing rate (`0.0..=1.0`) of PCM16 samples.
///
/// Voiced human speech sits roughly in `0.01..0.38`; high-frequency mechanical clicks or white
/// hiss tend to spike above `0.48`.
pub fn compute_zcr(samples: &[i16]) -> f32 {
    if samples.len() < 2 {
        return 0.0;
    }
    let mut crossings = 0usize;
    for pair in samples.windows(2) {
        if (pair[0] >= 0) != (pair[1] >= 0) {
            crossings += 1;
        }
    }
    crossings as f32 / (samples.len() - 1) as f32
}

/// Stateful streaming Voice Activity Detector aligned to the shared recording clock.
pub struct VoiceActivityDetector {
    cfg: VadConfig,
    frame_samples: usize,
    pre_roll_frames: usize,
    hangover_frames: usize,
    max_frames: usize,
    noise_floor: f32,
    pending_pcm: Vec<i16>,
    pre_roll: VecDeque<(u64, Vec<i16>)>,
    consecutive_voice: usize,
    in_speech: bool,
    silence_frames: usize,
    active_start_ms: u64,
    active_samples: Vec<i16>,
    active_peak_rms: f32,
    active_frame_count: usize,
    emitted_count: usize,
    last_rms: f32,
}

impl VoiceActivityDetector {
    pub fn new(cfg: VadConfig) -> Self {
        let frame_samples = ((cfg.sample_rate as u64 * u64::from(cfg.frame_ms)) / 1000) as usize;
        let pre_roll_frames = (cfg.pre_roll_ms / u64::from(cfg.frame_ms).max(1)).max(1) as usize;
        let hangover_frames = (cfg.hangover_ms / u64::from(cfg.frame_ms).max(1)).max(1) as usize;
        let max_frames = (cfg.max_utterance_ms / u64::from(cfg.frame_ms).max(1)).max(10) as usize;
        Self {
            cfg,
            frame_samples: frame_samples.max(160),
            pre_roll_frames,
            hangover_frames,
            max_frames,
            noise_floor: 0.004,
            pending_pcm: Vec::new(),
            pre_roll: VecDeque::with_capacity(pre_roll_frames + 2),
            consecutive_voice: 0,
            in_speech: false,
            silence_frames: 0,
            active_start_ms: 0,
            active_samples: Vec::new(),
            active_peak_rms: 0.0,
            active_frame_count: 0,
            emitted_count: 0,
            last_rms: 0.0,
        }
    }

    /// Returns whether the detector is currently inside an active speech utterance.
    pub fn is_speaking(&self) -> bool {
        self.in_speech
    }

    /// Returns the most recently computed frame RMS (`0.0..=1.0`).
    pub fn last_rms(&self) -> f32 {
        self.last_rms
    }

    /// Feeds a chunk of mono 16kHz PCM samples whose end timestamp is `chunk_end_ms`.
    /// Returns zero or more completed speech segments.
    pub fn push_chunk(&mut self, samples: &[i16], chunk_end_ms: u64) -> Vec<AudioSegment> {
        self.pending_pcm.extend_from_slice(samples);
        let mut completed = Vec::new();
        let total_frames = self.pending_pcm.len() / self.frame_samples;
        if total_frames == 0 {
            return completed;
        }

        let frame_ms = u64::from(self.cfg.frame_ms);
        let consumed_samples = total_frames * self.frame_samples;
        let total_consumed_ms = total_frames as u64 * frame_ms;
        let first_frame_start_ms = chunk_end_ms.saturating_sub(total_consumed_ms);

        for i in 0..total_frames {
            let start = i * self.frame_samples;
            let frame = self.pending_pcm[start..start + self.frame_samples].to_vec();
            let frame_start_ms = first_frame_start_ms + i as u64 * frame_ms;
            if let Some(seg) = self.process_frame(frame, frame_start_ms) {
                completed.push(seg);
            }
        }
        self.pending_pcm.drain(..consumed_samples);
        completed
    }

    /// Flushes any active in-progress utterance at recording stop.
    pub fn flush(&mut self, now_ms: u64) -> Option<AudioSegment> {
        if !self.in_speech {
            return None;
        }
        self.finish_segment(now_ms)
    }

    fn process_frame(&mut self, frame: Vec<i16>, frame_start_ms: u64) -> Option<AudioSegment> {
        let rms = compute_rms(&frame);
        let zcr = compute_zcr(&frame);
        self.last_rms = rms;

        let threshold = (self.noise_floor * self.cfg.noise_multiplier).max(self.cfg.min_speech_rms);
        // Allow up to 0.68 ZCR so Chinese fricatives (s/sh/x/c/ch/f) don't break utterance onset.
        let voice_like = rms >= threshold && zcr <= 0.68;

        if !self.in_speech {
            if !voice_like {
                // Smoothly track ambient room noise when silent (capped so laptop fan never deafens VAD).
                self.noise_floor = (self.noise_floor * 0.96 + rms * 0.04).clamp(0.0008, 0.015);
            }
            self.pre_roll.push_back((frame_start_ms, frame));
            while self.pre_roll.len() > self.pre_roll_frames + self.cfg.trigger_frames {
                self.pre_roll.pop_front();
            }

            if voice_like {
                self.consecutive_voice += 1;
                if self.consecutive_voice >= self.cfg.trigger_frames {
                    self.in_speech = true;
                    self.silence_frames = 0;
                    self.active_samples.clear();
                    self.active_peak_rms = rms;
                    self.active_frame_count = 0;

                    if let Some((first_ms, _)) = self.pre_roll.front() {
                        self.active_start_ms = *first_ms;
                    } else {
                        self.active_start_ms = frame_start_ms;
                    }
                    while let Some((_, pre_frame)) = self.pre_roll.pop_front() {
                        self.active_peak_rms = self.active_peak_rms.max(compute_rms(&pre_frame));
                        self.active_samples.extend_from_slice(&pre_frame);
                        self.active_frame_count += 1;
                    }
                }
            } else {
                self.consecutive_voice = self.consecutive_voice.saturating_sub(1);
            }
            return None;
        }

        // Currently inside an active speech utterance.
        self.active_peak_rms = self.active_peak_rms.max(rms);
        self.active_samples.extend_from_slice(&frame);
        self.active_frame_count += 1;

        if voice_like {
            self.silence_frames = 0;
        } else {
            self.silence_frames += 1;
        }

        let frame_end_ms = frame_start_ms + u64::from(self.cfg.frame_ms);
        if self.silence_frames >= self.hangover_frames || self.active_frame_count >= self.max_frames
        {
            return self.finish_segment(frame_end_ms);
        }
        None
    }

    fn finish_segment(&mut self, end_ms: u64) -> Option<AudioSegment> {
        self.in_speech = false;
        self.consecutive_voice = 0;
        self.silence_frames = 0;

        let samples = std::mem::take(&mut self.active_samples);
        let duration_ms = (samples.len() as u64 * 1000) / u64::from(self.cfg.sample_rate.max(1));
        if duration_ms < self.cfg.min_utterance_ms {
            return None;
        }

        self.emitted_count += 1;
        Some(AudioSegment {
            index: self.emitted_count,
            start_ms: self.active_start_ms,
            end_ms: end_ms.max(self.active_start_ms + duration_ms),
            samples,
            peak_rms: self.active_peak_rms,
        })
    }
}
