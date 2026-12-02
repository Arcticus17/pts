use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use pts_core::PtsError;
use serde::{Deserialize, Serialize};

use crate::wav::ASR_SAMPLE_RATE;

#[cfg(windows)]
const MMSYSERR_NOERROR: u32 = 0;

/// A captured chunk of 16 kHz mono 16-bit PCM audio tagged with the shared monotonic clock.
#[derive(Debug, Clone)]
pub struct AudioChunk {
    pub end_ms: u64,
    pub samples: Vec<i16>,
}

/// Basic information about an available Windows audio input device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MicDeviceInfo {
    pub index: u32,
    pub name: String,
    pub channels: u16,
}

/// Lists Windows audio capture devices via WinMM (`waveInGetNumDevs` / `waveInGetDevCapsW`).
#[cfg(windows)]
pub fn list_mic_devices() -> Vec<MicDeviceInfo> {
    use windows::Win32::Media::Audio::{WAVEINCAPSW, waveInGetDevCapsW, waveInGetNumDevs};

    let count = unsafe { waveInGetNumDevs() };
    let mut devices = Vec::with_capacity(count as usize);
    for idx in 0..count {
        let mut caps = WAVEINCAPSW::default();
        let rc = unsafe {
            waveInGetDevCapsW(
                idx as usize,
                &mut caps,
                std::mem::size_of::<WAVEINCAPSW>() as u32,
            )
        };
        if rc == MMSYSERR_NOERROR {
            let pname = caps.szPname;
            let name_len = pname.iter().position(|&c| c == 0).unwrap_or(pname.len());
            let name = String::from_utf16_lossy(&pname[..name_len]);
            let channels = caps.wChannels;
            devices.push(MicDeviceInfo {
                index: idx,
                name,
                channels,
            });
        }
    }
    devices
}

#[cfg(not(windows))]
pub fn list_mic_devices() -> Vec<MicDeviceInfo> {
    Vec::new()
}

/// RAII handle for continuous 16 kHz mono 16-bit PCM microphone recording via Windows WinMM.
///
/// Using `waveInOpen(WAVE_MAPPER)` delegates device format negotiation and resampling directly
/// to the Windows audio engine so every USB, Bluetooth, or built-in microphone outputs clean
/// 16 kHz mono PCM with zero external dependencies.
pub struct MicCaptureGuard {
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MicCaptureGuard {
    /// Starts capturing 16 kHz mono PCM from the default system microphone (`WAVE_MAPPER`).
    pub fn start(origin: Instant) -> Result<(Self, Receiver<AudioChunk>), PtsError> {
        Self::start_with_device(origin, None)
    }

    /// Starts capturing 16 kHz mono PCM from a specific WinMM input device index (or default when `None`).
    #[cfg(windows)]
    pub fn start_with_device(
        origin: Instant,
        device_index: Option<u32>,
    ) -> Result<(Self, Receiver<AudioChunk>), PtsError> {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Media::Audio::{
            CALLBACK_EVENT, HWAVEIN, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR,
            WHDR_DONE, waveInAddBuffer, waveInClose, waveInGetNumDevs, waveInOpen,
            waveInPrepareHeader, waveInReset, waveInStart, waveInStop, waveInUnprepareHeader,
        };
        use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

        let dev_count = unsafe { waveInGetNumDevs() };
        if dev_count == 0 {
            return Err(PtsError::CaptureFailed(
                "未检测到可用麦克风设备（waveInGetNumDevs=0）".into(),
            ));
        }
        let target_dev = match device_index {
            Some(idx) if idx < dev_count => idx,
            _ => WAVE_MAPPER,
        };

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop_flag);
        let (tx, rx) = mpsc::channel::<AudioChunk>();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);

        let handle = thread::Builder::new()
            .name("pts-mic-capture".into())
            .spawn(move || {
                let event: HANDLE = match unsafe { CreateEventW(None, false, false, None) } {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("CreateEventW failed: {e}")));
                        return;
                    }
                };

                let fmt = WAVEFORMATEX {
                    wFormatTag: WAVE_FORMAT_PCM as u16,
                    nChannels: 1,
                    nSamplesPerSec: ASR_SAMPLE_RATE,
                    nAvgBytesPerSec: ASR_SAMPLE_RATE * 2,
                    nBlockAlign: 2,
                    wBitsPerSample: 16,
                    cbSize: 0,
                };

                let mut hwi = HWAVEIN::default();
                let open_rc = unsafe {
                    waveInOpen(
                        Some(&mut hwi),
                        target_dev,
                        &fmt,
                        event.0 as usize,
                        0,
                        CALLBACK_EVENT,
                    )
                };
                if open_rc != MMSYSERR_NOERROR {
                    unsafe {
                        let _ = CloseHandle(event);
                    }
                    let _ = ready_tx.send(Err(format!(
                        "waveInOpen failed with MMRESULT={open_rc} (请检查 Windows 麦克风权限)"
                    )));
                    return;
                }

                // 4 rotating buffers of 40 ms each (640 samples = 1280 bytes).
                const BUF_COUNT: usize = 4;
                const CHUNK_SAMPLES: usize = (ASR_SAMPLE_RATE as usize * 40) / 1000;
                const CHUNK_BYTES: u32 = (CHUNK_SAMPLES * 2) as u32;

                let mut buffers: Vec<Box<[i16; CHUNK_SAMPLES]>> =
                    (0..BUF_COUNT).map(|_| Box::new([0i16; CHUNK_SAMPLES])).collect();
                let mut headers: Vec<Box<WAVEHDR>> = (0..BUF_COUNT)
                    .map(|i| {
                        Box::new(WAVEHDR {
                            lpData: windows::core::PSTR(buffers[i].as_mut_ptr() as *mut u8),
                            dwBufferLength: CHUNK_BYTES,
                            ..Default::default()
                        })
                    })
                    .collect();

                for hdr in &mut headers {
                    let rc = unsafe {
                        waveInPrepareHeader(
                            hwi,
                            hdr.as_mut() as *mut WAVEHDR,
                            std::mem::size_of::<WAVEHDR>() as u32,
                        )
                    };
                    if rc != MMSYSERR_NOERROR {
                        let _ = ready_tx.send(Err(format!("waveInPrepareHeader failed: {rc}")));
                        unsafe {
                            let _ = waveInClose(hwi);
                            let _ = CloseHandle(event);
                        }
                        return;
                    }
                    let rc = unsafe {
                        waveInAddBuffer(
                            hwi,
                            hdr.as_mut() as *mut WAVEHDR,
                            std::mem::size_of::<WAVEHDR>() as u32,
                        )
                    };
                    if rc != MMSYSERR_NOERROR {
                        let _ = ready_tx.send(Err(format!("waveInAddBuffer failed: {rc}")));
                        unsafe {
                            let _ = waveInReset(hwi);
                            let _ = waveInClose(hwi);
                            let _ = CloseHandle(event);
                        }
                        return;
                    }
                }

                let start_rc = unsafe { waveInStart(hwi) };
                if start_rc != MMSYSERR_NOERROR {
                    let _ = ready_tx.send(Err(format!("waveInStart failed: {start_rc}")));
                    unsafe {
                        let _ = waveInReset(hwi);
                        let _ = waveInClose(hwi);
                        let _ = CloseHandle(event);
                    }
                    return;
                }

                let _ = ready_tx.send(Ok(()));

                while !stop_bg.load(Ordering::Relaxed) {
                    let _ = unsafe { WaitForSingleObject(event, 50) };
                    let now_ms = origin.elapsed().as_millis() as u64;

                    for (idx, hdr) in headers.iter_mut().enumerate() {
                        let flags = hdr.dwFlags;
                        if (flags & WHDR_DONE) != 0 {
                            let bytes_rec = hdr.dwBytesRecorded as usize;
                            let sample_count = (bytes_rec / 2).min(CHUNK_SAMPLES);
                            if sample_count > 0 {
                                let samples = buffers[idx][..sample_count].to_vec();
                                if tx
                                    .send(AudioChunk {
                                        end_ms: now_ms,
                                        samples,
                                    })
                                    .is_err()
                                {
                                    stop_bg.store(true, Ordering::SeqCst);
                                    break;
                                }
                            }
                            if !stop_bg.load(Ordering::Relaxed) {
                                hdr.dwBytesRecorded = 0;
                                hdr.dwFlags &= !WHDR_DONE;
                                let _ = unsafe {
                                    waveInAddBuffer(
                                        hwi,
                                        hdr.as_mut() as *mut WAVEHDR,
                                        std::mem::size_of::<WAVEHDR>() as u32,
                                    )
                                };
                            }
                        }
                    }
                }

                unsafe {
                    let _ = waveInStop(hwi);
                    let _ = waveInReset(hwi);
                    for hdr in &mut headers {
                        let _ = waveInUnprepareHeader(
                            hwi,
                            hdr.as_mut() as *mut WAVEHDR,
                            std::mem::size_of::<WAVEHDR>() as u32,
                        );
                    }
                    let _ = waveInClose(hwi);
                    let _ = CloseHandle(event);
                }
            })
            .map_err(|e| {
                PtsError::CaptureFailed(format!("failed to spawn mic capture thread: {e}"))
            })?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok((
                Self {
                    stop_flag,
                    handle: Some(handle),
                },
                rx,
            )),
            Ok(Err(msg)) => {
                let _ = handle.join();
                Err(PtsError::CaptureFailed(msg))
            }
            Err(e) => {
                let _ = handle.join();
                Err(PtsError::CaptureFailed(format!(
                    "mic startup channel error: {e}"
                )))
            }
        }
    }

    #[cfg(not(windows))]
    pub fn start_with_device(
        _origin: Instant,
        _device_index: Option<u32>,
    ) -> Result<(Self, Receiver<AudioChunk>), PtsError> {
        Err(PtsError::CaptureFailed(
            "microphone capture is only supported on Windows".into(),
        ))
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for MicCaptureGuard {
    fn drop(&mut self) {
        self.stop();
    }
}
