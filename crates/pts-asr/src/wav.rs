use std::fs;
use std::path::Path;

use pts_core::PtsError;

/// Standard ASR sample rate (16 kHz mono 16-bit PCM).
pub const ASR_SAMPLE_RATE: u32 = 16_000;
pub const ASR_CHANNELS: u16 = 1;
pub const ASR_BITS_PER_SAMPLE: u16 = 16;

/// Encodes mono 16-bit PCM samples into standard RIFF/WAVE bytes.
pub fn encode_wav_pcm16(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let riff_len = 36u32.saturating_add(data_len);
    let byte_rate = sample_rate * u32::from(ASR_CHANNELS) * u32::from(ASR_BITS_PER_SAMPLE / 8);
    let block_align = ASR_CHANNELS * (ASR_BITS_PER_SAMPLE / 8);

    let mut buf = Vec::with_capacity(44 + data_len as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_len.to_le_bytes());
    buf.extend_from_slice(b"WAVE");

    // fmt subchunk
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM format = 1
    buf.extend_from_slice(&ASR_CHANNELS.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&block_align.to_le_bytes());
    buf.extend_from_slice(&ASR_BITS_PER_SAMPLE.to_le_bytes());

    // data subchunk
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_len.to_le_bytes());
    for &sample in samples {
        buf.extend_from_slice(&sample.to_le_bytes());
    }
    buf
}

/// Writes mono 16-bit PCM samples to a `.wav` file on disk.
pub fn write_wav_pcm16(path: &Path, samples: &[i16], sample_rate: u32) -> Result<(), PtsError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = encode_wav_pcm16(samples, sample_rate);
    fs::write(path, bytes)?;
    Ok(())
}

/// Decodes a standard 16-bit mono PCM WAV buffer back into `(sample_rate, samples)`.
pub fn decode_wav_pcm16(bytes: &[u8]) -> Result<(u32, Vec<i16>), PtsError> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(PtsError::InvalidArgument("invalid WAV header".into()));
    }
    let mut offset = 12usize;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut bits_per_sample = 0u16;
    let mut pcm_bytes: Option<&[u8]> = None;

    while offset + 8 <= bytes.len() {
        let tag = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        offset += 8;
        if offset + size > bytes.len() {
            return Err(PtsError::InvalidArgument("truncated WAV chunk".into()));
        }
        let body = &bytes[offset..offset + size];
        if tag == b"fmt " && body.len() >= 16 {
            let audio_fmt = u16::from_le_bytes([body[0], body[1]]);
            if audio_fmt != 1 {
                return Err(PtsError::InvalidArgument(format!(
                    "unsupported WAV format code {audio_fmt} (expected PCM=1)"
                )));
            }
            channels = u16::from_le_bytes([body[2], body[3]]);
            sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            bits_per_sample = u16::from_le_bytes([body[14], body[15]]);
        } else if tag == b"data" {
            pcm_bytes = Some(body);
        }
        offset += size + (size % 2);
    }

    if sample_rate == 0 || channels != 1 || bits_per_sample != 16 {
        return Err(PtsError::InvalidArgument(format!(
            "unsupported WAV PCM layout: rate={sample_rate}, ch={channels}, bits={bits_per_sample}"
        )));
    }
    let data = pcm_bytes.ok_or_else(|| PtsError::InvalidArgument("WAV missing data chunk".into()))?;
    let mut samples = Vec::with_capacity(data.len() / 2);
    for pair in data.chunks_exact(2) {
        samples.push(i16::from_le_bytes([pair[0], pair[1]]));
    }
    Ok((sample_rate, samples))
}
