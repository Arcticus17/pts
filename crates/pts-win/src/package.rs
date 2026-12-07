use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use pts_core::{
    ArchiveEntry, LocatorBundle, NodeKind, PtsError, RedactOptions, SkillPackage, read_zip_store,
    redact_skill_for_share, render_skill_markdown, sanitize_archive_path, write_zip_store,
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
    #[serde(default)]
    pub subskills_bundled: usize,
    pub total_bytes: usize,
}

/// Summary returned after importing a `.skill` archive into the local Skill Library.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportReport {
    pub skill_dir: String,
    pub skill_id: String,
    pub skill_name: String,
    pub step_count: usize,
    #[serde(default)]
    pub subskills_imported: usize,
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

fn collect_locators_from_pkg<'a>(pkg: &'a SkillPackage) -> Vec<&'a LocatorBundle> {
    let mut out: Vec<&'a LocatorBundle> = Vec::new();
    for step in &pkg.steps {
        if let Some(loc) = &step.locator {
            out.push(loc);
        }
    }
    if let Some(wf) = &pkg.workflow {
        for node in &wf.nodes {
            match &node.kind {
                NodeKind::UiAction { step } => {
                    if let Some(loc) = &step.locator {
                        out.push(loc);
                    }
                }
                NodeKind::Extract { locator: Some(loc), .. } => out.push(loc),
                _ => {}
            }
        }
    }
    out
}

fn collect_subskill_ids(pkg: &SkillPackage) -> Vec<String> {
    let Some(wf) = &pkg.workflow else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for node in &wf.nodes {
        if let NodeKind::SubSkill { skill_id, .. } = &node.kind {
            let trimmed = skill_id.trim();
            if !trimmed.is_empty() && !out.iter().any(|x| x == trimmed) {
                out.push(trimmed.to_string());
            }
        }
    }
    out
}

fn find_sibling_skill_dir(root_skill_dir: &Path, child_id: &str) -> Option<PathBuf> {
    let parent = root_skill_dir.parent()?;
    let direct = parent.join(child_id);
    if direct.join("skill.json").is_file() {
        return Some(direct);
    }
    let entries = fs::read_dir(parent).ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        let sf = dir.join("skill.json");
        if !sf.is_file() {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(&sf) {
            if let Ok(pkg) = serde_json::from_str::<SkillPackage>(&raw) {
                if pkg.id == child_id {
                    return Some(dir);
                }
            }
        }
    }
    None
}

fn pack_skill_entries(
    skill_dir: &Path,
    prefix: &str,
    opts: RedactOptions,
    entries: &mut Vec<ArchiveEntry>,
) -> Result<(SkillPackage, usize, usize), PtsError> {
    let raw = fs::read_to_string(skill_dir.join("skill.json"))?;
    let pkg: SkillPackage = serde_json::from_str(&raw)?;
    let redacted = redact_skill_for_share(&pkg, opts);

    let json_bytes = serde_json::to_string_pretty(&redacted.package)?.into_bytes();
    let md_bytes = redacted.markdown.into_bytes();

    entries.push(ArchiveEntry {
        path: format!("{prefix}skill.json"),
        bytes: json_bytes,
    });
    entries.push(ArchiveEntry {
        path: format!("{prefix}SKILL.md"),
        bytes: md_bytes,
    });

    let mut seen_assets = HashSet::new();
    let mut blurred_images = 0usize;

    for loc in collect_locators_from_pkg(&redacted.package) {
        if let Some(crop_rel) = loc.visual.crop_path.as_deref() {
            if let Ok(clean_rel) = sanitize_archive_path(crop_rel) {
                if seen_assets.insert(clean_rel.clone()) {
                    let full = skill_dir.join(&clean_rel);
                    if full.is_file() {
                        entries.push(ArchiveEntry {
                            path: format!("{prefix}{clean_rel}"),
                            bytes: fs::read(&full)?,
                        });
                    }
                }
            }
        }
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
                            path: format!("{prefix}{clean_rel}"),
                            bytes,
                        });
                    }
                }
            }
        }
    }

    let redacted_count = redacted.redacted_count;
    Ok((redacted.package, redacted_count, blurred_images))
}

/// Exports `skill_dir` as a privacy-redacted, self-contained `.skill` ZIP package at `out_file`.
///
/// Explicitly excludes local `session.json`, `timeline.txt`, `patches/`, `assets/audio/`,
/// and `skill.draft.json`. Recursively bundles any referenced `SubSkill` dependencies under
/// `subskills/<child_id>/`, scrubbing sensitive strings and applying Focus-Mask privacy blur
/// on `*-context.png` screenshots.
pub fn export_skill_bundle(
    skill_dir: &Path,
    out_file: &Path,
    opts: RedactOptions,
) -> Result<ExportReport, PtsError> {
    let mut entries = Vec::new();
    let (root_pkg, mut redacted_fields, mut blurred_images) =
        pack_skill_entries(skill_dir, "", opts, &mut entries)?;

    let mut visited_subskills = HashSet::new();
    visited_subskills.insert(root_pkg.id.clone());
    let mut queue: VecDeque<String> = collect_subskill_ids(&root_pkg).into_iter().collect();
    let mut subskills_bundled = 0usize;

    while let Some(child_id) = queue.pop_front() {
        if !visited_subskills.insert(child_id.clone()) {
            continue;
        }
        let Some(child_dir) = find_sibling_skill_dir(skill_dir, &child_id) else {
            continue;
        };
        let sub_prefix = format!("subskills/{}/", safe_slug(&child_id));
        let (child_pkg, child_redacted, child_blurred) =
            pack_skill_entries(&child_dir, &sub_prefix, opts, &mut entries)?;
        redacted_fields += child_redacted;
        blurred_images += child_blurred;
        subskills_bundled += 1;

        for nested in collect_subskill_ids(&child_pkg) {
            if !visited_subskills.contains(&nested) {
                queue.push_back(nested);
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
        skill_id: root_pkg.id,
        step_count: root_pkg.steps.len(),
        redacted_fields,
        blurred_images,
        subskills_bundled,
        total_bytes: zip_bytes.len(),
    })
}

fn pick_unique_dest(skills_root: &Path, base_slug: &str) -> (String, PathBuf) {
    let mut dest_id = base_slug.to_string();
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
    (dest_id, dest_dir)
}

fn remap_subskill_ids(pkg: &mut SkillPackage, remap: &HashMap<String, String>) -> bool {
    let Some(wf) = pkg.workflow.as_mut() else {
        return false;
    };
    let mut changed = false;
    for node in &mut wf.nodes {
        if let NodeKind::SubSkill { skill_id, .. } = &mut node.kind {
            if let Some(mapped) = remap.get(skill_id) {
                if mapped != skill_id {
                    *skill_id = mapped.clone();
                    changed = true;
                }
            }
        }
    }
    changed
}

/// Validates and imports a `.skill` archive (including any bundled `subskills/*`) into `skills_root`
/// under unique non-colliding folders, rewriting remapped `SubSkill` references automatically.
pub fn import_skill_bundle(skill_file: &Path, skills_root: &Path) -> Result<ImportReport, PtsError> {
    let zip_bytes = fs::read(skill_file)?;
    let entries = read_zip_store(&zip_bytes)?;
    fs::create_dir_all(skills_root)?;

    let mut root_entries: Vec<ArchiveEntry> = Vec::new();
    let mut subskill_buckets: HashMap<String, Vec<ArchiveEntry>> = HashMap::new();

    for entry in entries {
        let clean = sanitize_archive_path(&entry.path)?;
        if let Some(rest) = clean.strip_prefix("subskills/") {
            if let Some((bucket, rel)) = rest.split_once('/') {
                if !bucket.is_empty() && !rel.is_empty() {
                    subskill_buckets
                        .entry(bucket.to_string())
                        .or_default()
                        .push(ArchiveEntry {
                            path: rel.to_string(),
                            bytes: entry.bytes,
                        });
                    continue;
                }
            }
        }
        root_entries.push(ArchiveEntry {
            path: clean,
            bytes: entry.bytes,
        });
    }

    // 1. First allocate destinations for any bundled subskills and record ID remapping.
    let mut id_remap: HashMap<String, String> = HashMap::new();
    let mut parsed_subskills: Vec<(String, PathBuf, SkillPackage, Vec<ArchiveEntry>)> = Vec::new();
    for (_bucket, sub_entries) in subskill_buckets {
        let Some(sf) = sub_entries.iter().find(|e| e.path == "skill.json") else {
            continue;
        };
        let sub_pkg: SkillPackage = serde_json::from_slice(&sf.bytes)?;
        let orig_id = sub_pkg.id.clone();
        let (dest_id, dest_dir) = pick_unique_dest(skills_root, &safe_slug(&orig_id));
        id_remap.insert(orig_id, dest_id.clone());
        parsed_subskills.push((dest_id, dest_dir, sub_pkg, sub_entries));
    }

    // 2. Write subskills (updating both own ID and any nested SubSkill references).
    let mut subskills_imported = 0usize;
    for (dest_id, dest_dir, mut sub_pkg, sub_entries) in parsed_subskills {
        fs::create_dir_all(dest_dir.join("assets"))?;
        let mut need_rewrite = sub_pkg.id != dest_id;
        if need_rewrite {
            sub_pkg.id = dest_id;
        }
        if remap_subskill_ids(&mut sub_pkg, &id_remap) {
            need_rewrite = true;
        }
        let mut wrote_md = false;
        for entry in sub_entries {
            let target = dest_dir.join(&entry.path);
            if let Some(p) = target.parent() {
                fs::create_dir_all(p)?;
            }
            if entry.path == "skill.json" && need_rewrite {
                fs::write(&target, serde_json::to_string_pretty(&sub_pkg)?)?;
            } else {
                if entry.path == "SKILL.md" {
                    wrote_md = true;
                }
                fs::write(&target, &entry.bytes)?;
            }
        }
        if !wrote_md {
            fs::write(dest_dir.join("SKILL.md"), render_skill_markdown(&sub_pkg))?;
        }
        subskills_imported += 1;
    }

    // 3. Import root skill and rewrite any remapped SubSkill references inside its workflow.
    let skill_json_entry = root_entries
        .iter()
        .find(|e| e.path == "skill.json")
        .ok_or_else(|| PtsError::InvalidArgument(".skill 包缺少 skill.json".into()))?;
    let mut pkg: SkillPackage = serde_json::from_slice(&skill_json_entry.bytes)?;

    let (dest_id, dest_dir) = pick_unique_dest(skills_root, &safe_slug(&pkg.id));
    fs::create_dir_all(dest_dir.join("assets"))?;

    let mut need_rewrite = pkg.id != dest_id;
    if need_rewrite {
        pkg.id = dest_id;
    }
    if remap_subskill_ids(&mut pkg, &id_remap) {
        need_rewrite = true;
    }

    let mut wrote_markdown = false;
    for entry in &root_entries {
        let target = dest_dir.join(&entry.path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        if entry.path == "skill.json" && need_rewrite {
            fs::write(&target, serde_json::to_string_pretty(&pkg)?)?;
        } else {
            if entry.path == "SKILL.md" {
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
        subskills_imported,
    })
}
