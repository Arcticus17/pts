use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use pts_core::{
    ArchiveEntry, PtsError, RedactOptions, SkillPackage, read_zip_store, redact_skill_for_share,
    render_skill_markdown, sanitize_archive_path, write_zip_store,
};
use serde::{Deserialize, Serialize};

use crate::frame::RgbaFrame;

/// Summary returned after exporting a privacy-redacted `.skill` archive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportReport {
    pub output_path: String,
    pub skill_id: String,
    pub step_count: usize,
    pub redacted_fields: usize,
    pub blurred_images: usize,
    pub total_bytes: usize,
}

/// Summary returned after importing a `.skill` archive into the local Skill Library.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportReport {
    pub skill_dir: String,
    pub skill_id: String,
    pub skill_name: String,
    pub step_count: usize,
}

fn safe_slug(raw: &str) -> String {
    let mut out: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "imported-skill".into()
    } else {
        trimmed.chars().take(48).collect()
    }
}

/// Exports `skill_dir` as a privacy-redacted `.skill` ZIP package at `out_file`.
///
/// Explicitly excludes local `session.json`, `timeline.txt`, `patches/`, `assets/audio/`,
/// and `skill.draft.json`. Optionally scrubs sensitive strings and applies Focus-Mask privacy
/// pixelation outside the target bounding box on all `*-context.png` tutorial screenshots.
pub fn export_skill_bundle(
    skill_dir: &Path,
    out_file: &Path,
    opts: RedactOptions,
) -> Result<ExportReport, PtsError> {
    let raw = fs::read_to_string(skill_dir.join("skill.json"))?;
    let pkg: SkillPackage = serde_json::from_str(&raw)?;
    let redacted = redact_skill_for_share(&pkg, opts);

    let json_bytes = serde_json::to_string_pretty(&redacted.package)?.into_bytes();
    let md_bytes = redacted.markdown.into_bytes();

    let mut entries = vec![
        ArchiveEntry {
            path: "skill.json".into(),
            bytes: json_bytes,
        },
        ArchiveEntry {
            path: "SKILL.md".into(),
            bytes: md_bytes,
        },
    ];

    let mut seen_assets = HashSet::new();
    let mut blurred_images = 0usize;

    for step in &redacted.package.steps {
        let Some(loc) = &step.locator else {
            continue;
        };
        // 1. Keep crisp button crop template for 0-Token Tier 2 replay on the recipient's PC.
        if let Some(crop_rel) = loc.visual.crop_path.as_deref() {
            if let Ok(clean_rel) = sanitize_archive_path(crop_rel) {
                if seen_assets.insert(clean_rel.clone()) {
                    let full = skill_dir.join(&clean_rel);
                    if full.is_file() {
                        entries.push(ArchiveEntry {
                            path: clean_rel,
                            bytes: fs::read(&full)?,
                        });
                    }
                }
            }
        }
        // 2. Context tutorial screenshot: apply Focus-Mask privacy pixelation outside target box.
        if let Some(ctx_rel) = loc.visual.context_path.as_deref() {
            if let Ok(clean_rel) = sanitize_archive_path(ctx_rel) {
                if seen_assets.insert(clean_rel.clone()) {
                    let full = skill_dir.join(&clean_rel);
                    if full.is_file() {
                        let bytes = if opts.blur_context_screenshots {
                            match RgbaFrame::load_png(&full) {
                                Ok(mut frame) => {
                                    frame.apply_focus_privacy_blur(loc.visual.rel_rect, 110, 14);
                                    blurred_images += 1;
                                    frame.encode_png_bytes()?
                                }
                                Err(_) => fs::read(&full)?,
                            }
                        } else {
                            fs::read(&full)?
                        };
                        entries.push(ArchiveEntry {
                            path: clean_rel,
                            bytes,
                        });
                    }
                }
            }
        }
    }

    let zip_bytes = write_zip_store(&entries)?;
    if let Some(parent) = out_file.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = out_file.with_extension("skill.tmp");
    fs::write(&tmp, &zip_bytes)?;
    if fs::rename(&tmp, out_file).is_err() {
        fs::write(out_file, &zip_bytes)?;
        let _ = fs::remove_file(&tmp);
    }

    Ok(ExportReport {
        output_path: out_file.to_string_lossy().into_owned(),
        skill_id: redacted.package.id,
        step_count: redacted.package.steps.len(),
        redacted_fields: redacted.redacted_count,
        blurred_images,
        total_bytes: zip_bytes.len(),
    })
}

/// Validates and imports a `.skill` archive into `skills_root` under a unique non-colliding folder.
pub fn import_skill_bundle(skill_file: &Path, skills_root: &Path) -> Result<ImportReport, PtsError> {
    let zip_bytes = fs::read(skill_file)?;
    let entries = read_zip_store(&zip_bytes)?;

    let skill_json_entry = entries
        .iter()
        .find(|e| e.path == "skill.json")
        .ok_or_else(|| PtsError::InvalidArgument(".skill 包缺少 skill.json".into()))?;
    let mut pkg: SkillPackage = serde_json::from_slice(&skill_json_entry.bytes)?;

    let base_slug = safe_slug(&pkg.id);
    fs::create_dir_all(skills_root)?;
    let mut dest_id = base_slug.clone();
    let mut dest_dir: PathBuf = skills_root.join(&dest_id);
    if dest_dir.exists() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            % 100_000;
        let mut seq = 0u32;
        loop {
            dest_id = if seq == 0 {
                format!("{base_slug}-imp-{stamp}")
            } else {
                format!("{base_slug}-imp-{stamp}-{seq}")
            };
            dest_dir = skills_root.join(&dest_id);
            if !dest_dir.exists() {
                break;
            }
            seq += 1;
        }
    }
    fs::create_dir_all(dest_dir.join("assets"))?;

    // Sync package id if deduplicated folder name differs so skill listing stays unique.
    let id_changed = pkg.id != dest_id;
    if id_changed {
        pkg.id = dest_id.clone();
    }

    let mut wrote_markdown = false;
    for entry in &entries {
        let rel = sanitize_archive_path(&entry.path)?;
        let target = dest_dir.join(&rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        if rel == "skill.json" && id_changed {
            fs::write(&target, serde_json::to_string_pretty(&pkg)?)?;
        } else {
            if rel == "SKILL.md" {
                wrote_markdown = true;
            }
            fs::write(&target, &entry.bytes)?;
        }
    }
    if !wrote_markdown {
        fs::write(dest_dir.join("SKILL.md"), render_skill_markdown(&pkg))?;
    }

    Ok(ImportReport {
        skill_dir: dest_dir.to_string_lossy().into_owned(),
        skill_id: pkg.id,
        skill_name: pkg.name,
        step_count: pkg.steps.len(),
    })
}
