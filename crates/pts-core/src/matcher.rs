use std::collections::HashSet;

use crate::skill::{RectPx, RelRect, UiaLocator};

/// Candidate UI Automation element discovered inside a target window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiaCandidate {
    pub locator: UiaLocator,
    pub rect: RectPx,
}

/// Scores how well `candidate` matches the recorded `target` UIA locator.
///
/// Weights:
/// - `automation_id` exact match: `+50`
/// - `control_type` exact match (case-insensitive): `+20`
/// - `name` exact match: `+35` (partial containment: `+15`)
/// - `aria_role` exact match: `+15`
/// - ancestor overlap: up to `+20`
/// - normalized position proximity inside `window`: up to `+15`
pub fn score_uia_candidate(
    target: &UiaLocator,
    expected_rel: &RelRect,
    window: &RectPx,
    candidate: &UiaCandidate,
) -> u32 {
    let mut score: u32 = 0;

    if let (Some(t_id), Some(c_id)) = (
        target.automation_id.as_deref().filter(|s| !s.is_empty()),
        candidate
            .locator
            .automation_id
            .as_deref()
            .filter(|s| !s.is_empty()),
    ) {
        if t_id == c_id {
            score += 50;
        }
    }

    if !target.control_type.is_empty()
        && target
            .control_type
            .eq_ignore_ascii_case(&candidate.locator.control_type)
    {
        score += 20;
    }

    if let (Some(t_name), Some(c_name)) = (
        target.name.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        candidate
            .locator
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        if t_name == c_name {
            score += 35;
        } else if t_name.to_lowercase().contains(&c_name.to_lowercase())
            || c_name.to_lowercase().contains(&t_name.to_lowercase())
        {
            score += 15;
        }
    }

    if let (Some(t_role), Some(c_role)) = (
        target.aria_role.as_deref().filter(|s| !s.is_empty()),
        candidate.locator.aria_role.as_deref().filter(|s| !s.is_empty()),
    ) {
        if t_role.eq_ignore_ascii_case(c_role) {
            score += 15;
        }
    }

    if !target.ancestors.is_empty() && !candidate.locator.ancestors.is_empty() {
        let target_set: HashSet<&str> = target.ancestors.iter().map(String::as_str).collect();
        let hits = candidate
            .locator
            .ancestors
            .iter()
            .filter(|anc| target_set.contains(anc.as_str()))
            .count();
        let ratio = hits as f64 / target.ancestors.len() as f64;
        score += (ratio * 20.0).round() as u32;
    }

    let cand_rel = candidate.rect.normalize_in(window);
    let dx = (cand_rel.x + cand_rel.width * 0.5) - (expected_rel.x + expected_rel.width * 0.5);
    let dy = (cand_rel.y + cand_rel.height * 0.5) - (expected_rel.y + expected_rel.height * 0.5);
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 0.30 {
        let prox = ((1.0 - dist / 0.30) * 15.0).round() as u32;
        score += prox;
    }

    score
}

/// Minimum luminance standard deviation required for a crop to be considered
/// matchable by Tier 2 template correlation (rejects flat/blank regions).
pub const MIN_TEMPLATE_STDDEV: f64 = 6.0;

/// 8-bit grayscale image buffer used by Tier 2 local visual matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrayImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl GrayImage {
    /// Converts tightly-packed RGBA bytes into luminance grayscale.
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Self {
        let expected_len = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        let mut pixels = Vec::with_capacity((width as usize).saturating_mul(height as usize));
        let slice = if rgba.len() >= expected_len {
            &rgba[..expected_len]
        } else {
            rgba
        };
        for chunk in slice.chunks_exact(4) {
            let luma = (77 * u32::from(chunk[0])
                + 150 * u32::from(chunk[1])
                + 29 * u32::from(chunk[2]))
                >> 8;
            pixels.push(luma as u8);
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Crops a rectangular region `(x, y, w, h)` clamped within bounds.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Option<Self> {
        if w == 0 || h == 0 || x >= self.width || y >= self.height {
            return None;
        }
        let max_w = (self.width - x).min(w);
        let max_h = (self.height - y).min(h);
        if max_w == 0 || max_h == 0 {
            return None;
        }
        let mut pixels = Vec::with_capacity((max_w as usize) * (max_h as usize));
        for row in y..(y + max_h) {
            let start = (row as usize) * (self.width as usize) + (x as usize);
            pixels.extend_from_slice(&self.pixels[start..start + (max_w as usize)]);
        }
        Some(Self {
            width: max_w,
            height: max_h,
            pixels,
        })
    }

    /// Computes luminance standard deviation across all pixels.
    pub fn stddev(&self) -> f64 {
        if self.pixels.is_empty() {
            return 0.0;
        }
        let n = self.pixels.len() as f64;
        let mut sum = 0.0f64;
        let mut sum_sq = 0.0f64;
        for &p in &self.pixels {
            let v = f64::from(p);
            sum += v;
            sum_sq += v * v;
        }
        let mean = sum / n;
        (sum_sq / n - mean * mean).max(0.0).sqrt()
    }

    /// Computes the fraction of pixels (`0.0..=1.0`) whose luminance changed by at least
    /// `threshold` compared to `other` (strided by 2 for speed on large windows).
    pub fn frame_diff_ratio(&self, other: &GrayImage, threshold: u8) -> f32 {
        let w = self.width.min(other.width) as usize;
        let h = self.height.min(other.height) as usize;
        if w == 0 || h == 0 {
            return 0.0;
        }
        let step = if w >= 128 && h >= 128 { 2 } else { 1 };
        let mut changed = 0u64;
        let mut total = 0u64;
        let mut y = 0usize;
        while y < h {
            let row_a = y * (self.width as usize);
            let row_b = y * (other.width as usize);
            let mut x = 0usize;
            while x < w {
                let a = self.pixels[row_a + x];
                let b = other.pixels[row_b + x];
                if a.abs_diff(b) >= threshold {
                    changed += 1;
                }
                total += 1;
                x += step;
            }
            y += step;
        }
        if total == 0 {
            0.0
        } else {
            changed as f32 / total as f32
        }
    }

    /// Downsamples by 2x using 2x2 box averaging.
    pub fn downsample_2x(&self) -> Self {
        let out_w = self.width / 2;
        let out_h = self.height / 2;
        if out_w == 0 || out_h == 0 {
            return Self {
                width: 0,
                height: 0,
                pixels: Vec::new(),
            };
        }
        let src_w = self.width as usize;
        let mut pixels = Vec::with_capacity((out_w as usize) * (out_h as usize));
        for y in 0..(out_h as usize) {
            let row0 = (y * 2) * src_w;
            let row1 = row0 + src_w;
            for x in 0..(out_w as usize) {
                let sx = x * 2;
                let avg = (u32::from(self.pixels[row0 + sx])
                    + u32::from(self.pixels[row0 + sx + 1])
                    + u32::from(self.pixels[row1 + sx])
                    + u32::from(self.pixels[row1 + sx + 1]))
                    >> 2;
                pixels.push(avg as u8);
            }
        }
        Self {
            width: out_w,
            height: out_h,
            pixels,
        }
    }
}

/// Result of Tier 2 local template matching.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TemplateMatch {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub score: f32,
}

fn ncc_at(
    haystack: &GrayImage,
    needle: &GrayImage,
    ox: u32,
    oy: u32,
    step: u32,
) -> f32 {
    let mut sum_h = 0.0f64;
    let mut sum_n = 0.0f64;
    let mut sum_hh = 0.0f64;
    let mut sum_nn = 0.0f64;
    let mut sum_hn = 0.0f64;
    let mut count = 0u64;

    let step_usize = step.max(1) as usize;
    let hw = haystack.width as usize;
    let nw = needle.width as usize;

    let mut ny = 0usize;
    while ny < needle.height as usize {
        let hy = oy as usize + ny;
        let h_row = hy * hw;
        let n_row = ny * nw;
        let mut nx = 0usize;
        while nx < nw {
            let hv = f64::from(haystack.pixels[h_row + ox as usize + nx]);
            let nv = f64::from(needle.pixels[n_row + nx]);
            sum_h += hv;
            sum_n += nv;
            sum_hh += hv * hv;
            sum_nn += nv * nv;
            sum_hn += hv * nv;
            count += 1;
            nx += step_usize;
        }
        ny += step_usize;
    }

    if count == 0 {
        return -1.0;
    }
    let n = count as f64;
    let num = n * sum_hn - sum_h * sum_n;
    let var_h = (n * sum_hh - sum_h * sum_h).max(0.0);
    let var_n = (n * sum_nn - sum_n * sum_n).max(0.0);
    let denom = (var_h * var_n).sqrt();
    if denom < 1e-6 {
        // Flat regions have no discriminative texture; never claim a positive match.
        return 0.0;
    }
    (num / denom).clamp(-1.0, 1.0) as f32
}

/// Searches `haystack` for `needle` using coarse-to-fine normalized cross-correlation.
///
/// Rejects flat/low-texture templates (`stddev < MIN_TEMPLATE_STDDEV`) immediately to
/// avoid false-positive matches against uniform backgrounds. Uses a 2x downsampled
/// pyramid for large search windows.
pub fn find_template(
    haystack: &GrayImage,
    needle: &GrayImage,
    expected_center: Option<(u32, u32)>,
    search_radius: Option<u32>,
) -> Option<TemplateMatch> {
    if needle.width == 0
        || needle.height == 0
        || haystack.width < needle.width
        || haystack.height < needle.height
    {
        return None;
    }
    if needle.stddev() < MIN_TEMPLATE_STDDEV {
        return None;
    }

    let max_ox = haystack.width - needle.width;
    let max_oy = haystack.height - needle.height;

    let (min_x, max_x, min_y, max_y) = match (expected_center, search_radius) {
        (Some((cx, cy)), Some(radius)) => {
            let half_w = needle.width / 2;
            let half_h = needle.height / 2;
            let ex = cx.saturating_sub(half_w);
            let ey = cy.saturating_sub(half_h);
            (
                ex.saturating_sub(radius).min(max_ox),
                ex.saturating_add(radius).min(max_ox),
                ey.saturating_sub(radius).min(max_oy),
                ey.saturating_add(radius).min(max_oy),
            )
        }
        _ => (0, max_ox, 0, max_oy),
    };

    let search_area = u64::from(max_x - min_x + 1) * u64::from(max_y - min_y + 1);
    let use_pyramid = needle.width >= 24 && needle.height >= 24 && search_area > 30_000;

    let mut top_candidates: Vec<(f32, u32, u32)> = Vec::new();
    let refine_radius: u32;

    if use_pyramid {
        let ds_hay = haystack.downsample_2x();
        let ds_needle = needle.downsample_2x();
        if ds_needle.width == 0
            || ds_needle.height == 0
            || ds_hay.width < ds_needle.width
            || ds_hay.height < ds_needle.height
        {
            return None;
        }
        let ds_max_ox = ds_hay.width - ds_needle.width;
        let ds_max_oy = ds_hay.height - ds_needle.height;
        let ds_min_x = (min_x / 2).min(ds_max_ox);
        let ds_max_x = (max_x / 2).min(ds_max_ox);
        let ds_min_y = (min_y / 2).min(ds_max_oy);
        let ds_max_y = (max_y / 2).min(ds_max_oy);

        let ds_step = 2u32;
        let ds_sample = if ds_needle.width >= 16 && ds_needle.height >= 16 {
            2
        } else {
            1
        };

        let mut oy = ds_min_y;
        while oy <= ds_max_y {
            let mut ox = ds_min_x;
            while ox <= ds_max_x {
                let s = ncc_at(&ds_hay, &ds_needle, ox, oy, ds_sample);
                let full_x = (ox * 2).clamp(min_x, max_x);
                let full_y = (oy * 2).clamp(min_y, max_y);
                if top_candidates.len() < 8 {
                    top_candidates.push((s, full_x, full_y));
                    if top_candidates.len() == 8 {
                        top_candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
                    }
                } else if s > top_candidates[7].0 {
                    top_candidates[7] = (s, full_x, full_y);
                    top_candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
                }
                ox = ox.saturating_add(ds_step);
            }
            oy = oy.saturating_add(ds_step);
        }
        refine_radius = 4;
    } else {
        let coarse_step = 3u32;
        let sample_step = if needle.width >= 16 && needle.height >= 16 {
            2
        } else {
            1
        };

        let mut oy = min_y;
        while oy <= max_y {
            let mut ox = min_x;
            while ox <= max_x {
                let s = ncc_at(haystack, needle, ox, oy, sample_step);
                if top_candidates.len() < 8 {
                    top_candidates.push((s, ox, oy));
                    if top_candidates.len() == 8 {
                        top_candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
                    }
                } else if s > top_candidates[7].0 {
                    top_candidates[7] = (s, ox, oy);
                    top_candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
                }
                ox = ox.saturating_add(coarse_step);
            }
            oy = oy.saturating_add(coarse_step);
        }
        refine_radius = coarse_step;
    }

    if top_candidates.is_empty() {
        return None;
    }

    // Fine pass: exact pixel refinement around the top coarse peaks.
    let mut best: Option<TemplateMatch> = None;
    for &(_, cx, cy) in &top_candidates {
        let rx0 = cx.saturating_sub(refine_radius).max(min_x);
        let rx1 = cx.saturating_add(refine_radius).min(max_x);
        let ry0 = cy.saturating_sub(refine_radius).max(min_y);
        let ry1 = cy.saturating_add(refine_radius).min(max_y);

        for oy in ry0..=ry1 {
            for ox in rx0..=rx1 {
                let score = ncc_at(haystack, needle, ox, oy, 1);
                if best.is_none_or(|b| score > b.score) {
                    best = Some(TemplateMatch {
                        x: ox,
                        y: oy,
                        width: needle.width,
                        height: needle.height,
                        score,
                    });
                }
            }
        }
    }

    best
}
