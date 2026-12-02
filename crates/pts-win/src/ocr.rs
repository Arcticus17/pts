use pts_core::{PtsError, RectPx};
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

use crate::frame::RgbaFrame;

/// A recognized text region in physical screen coordinates returned by Windows WinRT OCR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrTextBox {
    pub text: String,
    pub rect: RectPx,
    pub is_line: bool,
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3000..=0x303F | 0xFF00..=0xFFEF
    )
}

/// Normalizes OCR text for matching: lowercases ASCII and collapses spaces between CJK
/// characters (Windows WinRT OCR inserts spaces between Chinese characters, e.g. `"发 送"`).
pub fn normalize_ocr_text(raw: &str) -> String {
    let chars: Vec<char> = raw.trim().chars().collect();
    let mut out = String::with_capacity(raw.len());
    for (i, &c) in chars.iter().enumerate() {
        if c.is_whitespace() {
            let prev_cjk = i > 0 && is_cjk(chars[i - 1]);
            let next_cjk = i + 1 < chars.len() && is_cjk(chars[i + 1]);
            if prev_cjk || next_cjk {
                continue;
            }
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out.trim().to_string()
}

/// Runs native Windows 10/11 offline WinRT OCR (`Windows.Media.Ocr.OcrEngine`) on `frame`.
///
/// Zero external model files, zero tokens, supports user-profile languages (including zh-CN & en-US).
pub fn recognize_frame_ocr(frame: &RgbaFrame) -> Result<Vec<OcrTextBox>, PtsError> {
    if frame.width == 0 || frame.height == 0 || frame.rgba.len() < (frame.width * frame.height * 4) as usize {
        return Ok(Vec::new());
    }

    // Convert RGBA8 -> BGRA8 expected by WinRT SoftwareBitmap.
    let mut bgra = Vec::with_capacity(frame.rgba.len());
    for px in frame.rgba.chunks_exact(4) {
        bgra.push(px[2]);
        bgra.push(px[1]);
        bgra.push(px[0]);
        bgra.push(px[3]);
    }

    let writer = DataWriter::new()
        .map_err(|e| PtsError::CaptureFailed(format!("WinRT DataWriter::new failed: {e}")))?;
    writer
        .WriteBytes(&bgra)
        .map_err(|e| PtsError::CaptureFailed(format!("WinRT DataWriter::WriteBytes failed: {e}")))?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|e| PtsError::CaptureFailed(format!("WinRT DataWriter::DetachBuffer failed: {e}")))?;

    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        frame.width as i32,
        frame.height as i32,
    )
    .map_err(|e| PtsError::CaptureFailed(format!("SoftwareBitmap creation failed: {e}")))?;

    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|e| {
        PtsError::CaptureFailed(format!("OcrEngine::TryCreateFromUserProfileLanguages failed: {e}"))
    })?;

    let ocr_result = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| PtsError::CaptureFailed(format!("OcrEngine::RecognizeAsync failed: {e}")))?
        .get()
        .map_err(|e| PtsError::CaptureFailed(format!("OcrEngine wait failed: {e}")))?;

    let lines = ocr_result
        .Lines()
        .map_err(|e| PtsError::CaptureFailed(format!("OcrResult::Lines failed: {e}")))?;

    let mut boxes = Vec::new();
    let line_count = lines.Size().unwrap_or(0);
    for i in 0..line_count {
        let Ok(line) = lines.GetAt(i) else {
            continue;
        };
        let line_text = line.Text().map(|s| s.to_string()).unwrap_or_default();
        let Ok(words) = line.Words() else {
            continue;
        };
        let word_count = words.Size().unwrap_or(0);
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;

        for j in 0..word_count {
            let Ok(word) = words.GetAt(j) else {
                continue;
            };
            let w_text = word.Text().map(|s| s.to_string()).unwrap_or_default();
            let Ok(r) = word.BoundingRect() else {
                continue;
            };
            let rx = frame.origin_x + r.X.round() as i32;
            let ry = frame.origin_y + r.Y.round() as i32;
            let rw = r.Width.round().max(1.0) as i32;
            let rh = r.Height.round().max(1.0) as i32;

            min_x = min_x.min(rx);
            min_y = min_y.min(ry);
            max_x = max_x.max(rx + rw);
            max_y = max_y.max(ry + rh);

            if !w_text.trim().is_empty() {
                boxes.push(OcrTextBox {
                    text: w_text,
                    rect: RectPx {
                        x: rx,
                        y: ry,
                        width: rw,
                        height: rh,
                    },
                    is_line: false,
                });
            }
        }

        if min_x < max_x && min_y < max_y && !line_text.trim().is_empty() {
            boxes.push(OcrTextBox {
                text: line_text,
                rect: RectPx {
                    x: min_x,
                    y: min_y,
                    width: max_x - min_x,
                    height: max_y - min_y,
                },
                is_line: true,
            });
        }
    }

    Ok(boxes)
}

/// Extracts concise clean visible text from a small pre-click crop for blackbox panes.
pub fn extract_dominant_ocr_text(crop: &RgbaFrame) -> Option<String> {
    let boxes = recognize_frame_ocr(crop).ok()?;
    let lines: Vec<String> = boxes
        .into_iter()
        .filter(|b| b.is_line)
        .map(|b| normalize_ocr_text(&b.text))
        .filter(|s| !s.is_empty())
        .collect();
    let joined = lines.join(" ");
    let trimmed = joined.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 48 {
        return None;
    }
    Some(trimmed.to_string())
}

/// Finds the best matching OCR bounding box for `query`, breaking ties by proximity to `expected_center`.
pub fn find_ocr_target(
    boxes: &[OcrTextBox],
    query: &str,
    expected_center: (i32, i32),
    window_rect: RectPx,
) -> Option<(RectPx, f32, String)> {
    let needle = normalize_ocr_text(query);
    if needle.chars().count() < 2 {
        return None;
    }
    let diag = ((window_rect.width.max(1) as f64).hypot(window_rect.height.max(1) as f64)).max(1.0);

    let mut best: Option<(RectPx, f32, String)> = None;
    for b in boxes {
        let hay = normalize_ocr_text(&b.text);
        if hay.is_empty() {
            continue;
        }
        let base_score = if hay == needle {
            0.94f32
        } else if hay.contains(&needle) {
            let ratio = (needle.chars().count() as f32 / hay.chars().count().max(1) as f32)
                .clamp(0.25, 1.0);
            0.74 + 0.14 * ratio
        } else if needle.contains(&hay) && hay.chars().count() >= 2 && b.is_line {
            let ratio = (hay.chars().count() as f32 / needle.chars().count().max(1) as f32)
                .clamp(0.25, 1.0);
            0.68 + 0.12 * ratio
        } else {
            continue;
        };

        let (cx, cy) = b.rect.center();
        let dist = ((cx - expected_center.0) as f64).hypot((cy - expected_center.1) as f64);
        let prox_bonus = (1.0 - (dist / diag).clamp(0.0, 1.0)) as f32 * 0.05;
        let total = (base_score + prox_bonus).min(0.99);

        if best.as_ref().is_none_or(|(_, s, _)| total > *s) {
            best = Some((b.rect, total, hay));
        }
    }
    best
}
