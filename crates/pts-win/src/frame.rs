use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use pts_core::{GrayImage, PtsError, RectPx, RelRect};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// Top-down RGBA screen capture buffer paired with virtual-screen origin.
#[derive(Debug, Clone)]
pub struct RgbaFrame {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl RgbaFrame {
    /// Converts this RGBA frame into an 8-bit grayscale buffer for Tier 2 matching.
    pub fn to_gray(&self) -> GrayImage {
        GrayImage::from_rgba(self.width, self.height, &self.rgba)
    }

    /// Crops a screen-space rectangle from this frame, clamping to frame bounds.
    pub fn crop_screen_rect(&self, rect: RectPx) -> Option<RgbaFrame> {
        if rect.width <= 0 || rect.height <= 0 || self.width == 0 || self.height == 0 {
            return None;
        }
        let frame_right = self.origin_x + self.width as i32;
        let frame_bottom = self.origin_y + self.height as i32;

        let x0 = rect.x.max(self.origin_x);
        let y0 = rect.y.max(self.origin_y);
        let x1 = (rect.x + rect.width).min(frame_right);
        let y1 = (rect.y + rect.height).min(frame_bottom);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }

        let crop_w = (x1 - x0) as u32;
        let crop_h = (y1 - y0) as u32;
        let src_ox = (x0 - self.origin_x) as usize;
        let src_oy = (y0 - self.origin_y) as usize;
        let src_stride = (self.width as usize) * 4;
        let dst_stride = (crop_w as usize) * 4;

        let mut rgba = Vec::with_capacity(dst_stride * (crop_h as usize));
        for row in 0..(crop_h as usize) {
            let start = (src_oy + row) * src_stride + src_ox * 4;
            rgba.extend_from_slice(&self.rgba[start..start + dst_stride]);
        }

        Some(RgbaFrame {
            origin_x: x0,
            origin_y: y0,
            width: crop_w,
            height: crop_h,
            rgba,
        })
    }

    /// Draws an opaque red border around `rect` (in screen coordinates) for tutorial screenshots.
    pub fn draw_red_box(&mut self, rect: RectPx, thickness: u32) {
        if self.width == 0 || self.height == 0 || rect.width <= 0 || rect.height <= 0 {
            return;
        }
        let t = thickness.max(1) as i32;
        let rx0 = rect.x - self.origin_x;
        let ry0 = rect.y - self.origin_y;
        let rx1 = rx0 + rect.width - 1;
        let ry1 = ry0 + rect.height - 1;

        let mut put_red = |px: i32, py: i32| {
            if px < 0 || py < 0 || px >= self.width as i32 || py >= self.height as i32 {
                return;
            }
            let idx = ((py as usize) * (self.width as usize) + (px as usize)) * 4;
            self.rgba[idx] = 239;
            self.rgba[idx + 1] = 68;
            self.rgba[idx + 2] = 68;
            self.rgba[idx + 3] = 255;
        };

        for offset in 0..t {
            let top = ry0 + offset;
            let bottom = ry1 - offset;
            for px in rx0..=rx1 {
                put_red(px, top);
                put_red(px, bottom);
            }
            let left = rx0 + offset;
            let right = rx1 - offset;
            for py in ry0..=ry1 {
                put_red(left, py);
                put_red(right, py);
            }
        }
    }

    /// Irreversibly pixelates everything outside the focus box (`focus_rel` expanded by `margin_px`)
    /// so shared tutorial screenshots keep the target button & red box sharp while hiding surrounding
    /// private chats, URLs, emails, or spreadsheets.
    pub fn apply_focus_privacy_blur(&mut self, focus_rel: RelRect, margin_px: i32, block_size: u32) {
        if self.width == 0 || self.height == 0 {
            return;
        }
        let w = self.width as i32;
        let h = self.height as i32;
        let block = block_size.max(4) as i32;

        let fx0 = ((focus_rel.x * f64::from(w)).round() as i32 - margin_px).clamp(0, w);
        let fy0 = ((focus_rel.y * f64::from(h)).round() as i32 - margin_px).clamp(0, h);
        let fx1 = (((focus_rel.x + focus_rel.width) * f64::from(w)).round() as i32 + margin_px)
            .clamp(0, w);
        let fy1 = (((focus_rel.y + focus_rel.height) * f64::from(h)).round() as i32 + margin_px)
            .clamp(0, h);

        let stride = (self.width as usize) * 4;
        let mut by = 0i32;
        while by < h {
            let y_end = (by + block).min(h);
            let mut bx = 0i32;
            while bx < w {
                let x_end = (bx + block).min(w);
                let cx = (bx + x_end) / 2;
                let cy = (by + y_end) / 2;
                // Keep pixels inside the focus zone completely untouched.
                if cx >= fx0 && cx < fx1 && cy >= fy0 && cy < fy1 {
                    bx += block;
                    continue;
                }

                let mut sr = 0u64;
                let mut sg = 0u64;
                let mut sb = 0u64;
                let mut sa = 0u64;
                let mut n = 0u64;
                for y in by..y_end {
                    let row_off = (y as usize) * stride;
                    for x in bx..x_end {
                        let idx = row_off + (x as usize) * 4;
                        sr += u64::from(self.rgba[idx]);
                        sg += u64::from(self.rgba[idx + 1]);
                        sb += u64::from(self.rgba[idx + 2]);
                        sa += u64::from(self.rgba[idx + 3]);
                        n += 1;
                    }
                }
                if n > 0 {
                    let ar = (sr / n) as u8;
                    let ag = (sg / n) as u8;
                    let ab = (sb / n) as u8;
                    let aa = (sa / n) as u8;
                    for y in by..y_end {
                        let row_off = (y as usize) * stride;
                        for x in bx..x_end {
                            if x >= fx0 && x < fx1 && y >= fy0 && y < fy1 {
                                continue;
                            }
                            let idx = row_off + (x as usize) * 4;
                            self.rgba[idx] = ar;
                            self.rgba[idx + 1] = ag;
                            self.rgba[idx + 2] = ab;
                            self.rgba[idx + 3] = aa;
                        }
                    }
                }
                bx += block;
            }
            by += block;
        }
    }

    /// Encodes this frame as in-memory PNG bytes (used by Tier 3 VLM self-healing).
    pub fn encode_png_bytes(&self) -> Result<Vec<u8>, PtsError> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut png_writer = encoder
                .write_header()
                .map_err(|e| PtsError::CaptureFailed(format!("png header failed: {e}")))?;
            png_writer
                .write_image_data(&self.rgba)
                .map_err(|e| PtsError::CaptureFailed(format!("png encode failed: {e}")))?;
        }
        Ok(out)
    }

    /// Encodes and saves this frame as a PNG file.
    pub fn save_png(&self, path: &Path) -> Result<(), PtsError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = File::create(path)?;
        let writer = BufWriter::new(file);
        let mut encoder = png::Encoder::new(writer, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut png_writer = encoder
            .write_header()
            .map_err(|e| PtsError::CaptureFailed(format!("png header failed: {e}")))?;
        png_writer
            .write_image_data(&self.rgba)
            .map_err(|e| PtsError::CaptureFailed(format!("png encode failed: {e}")))?;
        Ok(())
    }

    /// Loads an RGBA PNG file from disk.
    pub fn load_png(path: &Path) -> Result<RgbaFrame, PtsError> {
        let file = File::open(path)?;
        let decoder = png::Decoder::new(file);
        let mut reader = decoder
            .read_info()
            .map_err(|e| PtsError::CaptureFailed(format!("png decode header failed: {e}")))?;
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader
            .next_frame(&mut buf)
            .map_err(|e| PtsError::CaptureFailed(format!("png decode frame failed: {e}")))?;
        let raw = &buf[..info.buffer_size()];
        let rgba = match info.color_type {
            png::ColorType::Rgba => raw.to_vec(),
            png::ColorType::Rgb => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for px in raw.chunks_exact(3) {
                    out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
                out
            }
            png::ColorType::Grayscale => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for &g in raw {
                    out.extend_from_slice(&[g, g, g, 255]);
                }
                out
            }
            png::ColorType::GrayscaleAlpha => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for px in raw.chunks_exact(2) {
                    out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
                }
                out
            }
            other => {
                return Err(PtsError::CaptureFailed(format!(
                    "unsupported png color type: {other:?}"
                )));
            }
        };
        Ok(RgbaFrame {
            origin_x: 0,
            origin_y: 0,
            width: info.width,
            height: info.height,
            rgba,
        })
    }
}

/// Captures an arbitrary screen-space rectangle via GDI `BitBlt` + `GetDIBits`.
pub fn capture_rect(rect: RectPx) -> Result<RgbaFrame, PtsError> {
    if rect.width <= 0 || rect.height <= 0 {
        return Err(PtsError::InvalidArgument(format!(
            "capture_rect requires positive dimensions, got {}x{}",
            rect.width, rect.height
        )));
    }
    let width = rect.width as u32;
    let height = rect.height as u32;

    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err(PtsError::CaptureFailed("GetDC(None) failed".into()));
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_invalid() {
            let _ = ReleaseDC(None, screen_dc);
            return Err(PtsError::CaptureFailed("CreateCompatibleDC failed".into()));
        }
        let bitmap = CreateCompatibleBitmap(screen_dc, rect.width, rect.height);
        if bitmap.is_invalid() {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return Err(PtsError::CaptureFailed(
                "CreateCompatibleBitmap failed".into(),
            ));
        }

        let old_obj = SelectObject(mem_dc, bitmap);
        let blt_ok = BitBlt(
            mem_dc,
            0,
            0,
            rect.width,
            rect.height,
            screen_dc,
            rect.x,
            rect.y,
            SRCCOPY,
        )
        .is_ok();

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: rect.width,
                // Negative height requests top-down scanlines.
                biHeight: -rect.height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
        let lines = if blt_ok {
            GetDIBits(
                mem_dc,
                bitmap,
                0,
                height,
                Some(bgra.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        SelectObject(mem_dc, old_obj);
        let _ = DeleteObject(bitmap);
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);

        if !blt_ok || lines == 0 {
            return Err(PtsError::CaptureFailed(
                "BitBlt/GetDIBits failed during screen capture".into(),
            ));
        }

        // Convert BGRA -> RGBA and force opaque alpha.
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }

        Ok(RgbaFrame {
            origin_x: rect.x,
            origin_y: rect.y,
            width,
            height,
            rgba: bgra,
        })
    }
}

/// Captures the full Windows virtual screen spanning all monitors.
pub fn capture_virtual_screen() -> Result<RgbaFrame, PtsError> {
    let rect = unsafe {
        RectPx {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    };
    capture_rect(rect)
}

/// Continuously buffers recent desktop frames so clicks retrieve pre-click UI states
/// (solving dropdowns/menus that close immediately on click).
pub struct FrameRingBuffer {
    frames: Arc<Mutex<VecDeque<(u64, RgbaFrame)>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FrameRingBuffer {
    /// Starts sampling the virtual screen every `interval_ms` up to `capacity` frames.
    pub fn start(start_instant: Instant, interval_ms: u64, capacity: usize) -> Self {
        let frames = Arc::new(Mutex::new(VecDeque::with_capacity(capacity.max(2))));
        let stop = Arc::new(AtomicBool::new(false));
        let frames_bg = Arc::clone(&frames);
        let stop_bg = Arc::clone(&stop);
        let sleep_dur = Duration::from_millis(interval_ms.max(40));
        let cap = capacity.max(2);

        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                let t_ms = start_instant.elapsed().as_millis() as u64;
                if let Ok(frame) = capture_virtual_screen() {
                    if let Ok(mut guard) = frames_bg.lock() {
                        if guard.len() >= cap {
                            guard.pop_front();
                        }
                        guard.push_back((t_ms, frame));
                    }
                }
                thread::sleep(sleep_dur);
            }
        });

        Self {
            frames,
            stop,
            handle: Some(handle),
        }
    }

    /// Returns the newest frame captured at or before `t_ms - lead_ms`, falling back to
    /// the oldest available frame if recording just began.
    pub fn frame_before(&self, t_ms: u64, lead_ms: u64) -> Option<RgbaFrame> {
        let target = t_ms.saturating_sub(lead_ms);
        let guard = self.frames.lock().ok()?;
        guard
            .iter()
            .rev()
            .find(|(ts, _)| *ts <= target)
            .or_else(|| guard.front())
            .map(|(_, frame)| frame.clone())
    }

    /// Stops the background sampling thread.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for FrameRingBuffer {
    fn drop(&mut self) {
        self.stop();
    }
}
