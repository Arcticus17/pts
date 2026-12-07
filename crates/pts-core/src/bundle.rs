use std::collections::HashSet;

use crate::error::PtsError;
use crate::markdown::render_skill_markdown;
use crate::skill::{SkillPackage, StepAction};

const MAX_ARCHIVE_ENTRIES: usize = 256;
const MAX_ENTRY_BYTES: usize = 20 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;

/// A single in-memory file entry inside a `.skill` ZIP package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntry {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// Options controlling privacy redaction when exporting a shareable `.skill` package.
#[derive(Debug, Clone, Copy)]
pub struct RedactOptions {
    pub redact_sensitive_text: bool,
    pub blur_context_screenshots: bool,
}

impl Default for RedactOptions {
    fn default() -> Self {
        Self {
            redact_sensitive_text: true,
            blur_context_screenshots: true,
        }
    }
}

/// Result of redacting a `SkillPackage` prior to `.skill` export.
#[derive(Debug, Clone)]
pub struct RedactedSkill {
    pub package: SkillPackage,
    pub markdown: String,
    pub redacted_count: usize,
}

/// Computes standard IEEE 802.3 CRC-32 checksum required by the ZIP specification.
pub fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn is_allowed_skill_rel_parts(parts: &[&str]) -> bool {
    match parts {
        [file] => *file == "skill.json" || *file == "SKILL.md",
        ["assets", file] => file.ends_with(".png"),
        _ => false,
    }
}

/// Validates and normalizes an archive-relative path (prevents Zip Slip & disallows unexpected files).
pub fn sanitize_archive_path(raw: &str) -> Result<String, PtsError> {
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim_start_matches("./");
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.contains('\0')
        || trimmed.contains(':')
    {
        return Err(PtsError::InvalidArgument(format!(
            "unsafe archive path: {raw}"
        )));
    }
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || *p == "." || *p == "..")
    {
        return Err(PtsError::InvalidArgument(format!(
            "archive path contains traversal segment: {raw}"
        )));
    }
    let allowed = is_allowed_skill_rel_parts(&parts)
        || (parts.len() >= 3
            && parts[0] == "subskills"
            && parts[1]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            && is_allowed_skill_rel_parts(&parts[2..]));
    if !allowed {
        return Err(PtsError::InvalidArgument(format!(
            "disallowed file inside .skill archive: {raw}"
        )));
    }
    Ok(trimmed.to_string())
}

/// Encodes `entries` into a standard ZIP archive (Store method 0 + CRC-32).
///
/// Using Store mode requires zero external compression crates while keeping PNG-heavy `.skill`
/// packages virtually identical in size and 100% compatible with Explorer / 7-Zip / Python zipfile.
pub fn write_zip_store(entries: &[ArchiveEntry]) -> Result<Vec<u8>, PtsError> {
    if entries.len() > MAX_ARCHIVE_ENTRIES {
        return Err(PtsError::InvalidArgument(format!(
            "too many entries ({}) for .skill archive",
            entries.len()
        )));
    }

    let mut out = Vec::new();
    let mut central_dir = Vec::new();
    let mut seen = HashSet::new();
    let mut total_payload = 0usize;

    for entry in entries {
        let path = sanitize_archive_path(&entry.path)?;
        if !seen.insert(path.clone()) {
            return Err(PtsError::InvalidArgument(format!(
                "duplicate archive entry: {path}"
            )));
        }
        if entry.bytes.len() > MAX_ENTRY_BYTES {
            return Err(PtsError::InvalidArgument(format!(
                "archive entry too large: {path} ({} bytes)",
                entry.bytes.len()
            )));
        }
        total_payload = total_payload.saturating_add(entry.bytes.len());
        if total_payload > MAX_TOTAL_BYTES {
            return Err(PtsError::InvalidArgument(
                ".skill archive exceeds 64 MB limit".into(),
            ));
        }

        let name_bytes = path.as_bytes();
        let crc = crc32_ieee(&entry.bytes);
        let size = entry.bytes.len() as u32;
        let local_offset = out.len() as u32;
        let flags: u16 = 0x0800; // UTF-8 filename flag (EFS)

        // Local file header (30 bytes + filename)
        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed 2.0
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // method 0 = store
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0x5821u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes()); // compressed size
        out.extend_from_slice(&size.to_le_bytes()); // uncompressed size
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&entry.bytes);

        // Central directory file header (46 bytes + filename)
        central_dir.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central_dir.extend_from_slice(&flags.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // method 0 = store
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // mod time
        central_dir.extend_from_slice(&0x5821u16.to_le_bytes()); // mod date
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // disk number
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central_dir.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central_dir.extend_from_slice(&local_offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central_dir.len() as u32;
    let count = entries.len() as u16;
    out.extend_from_slice(&central_dir);

    // End of central directory record (22 bytes)
    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len

    Ok(out)
}

fn read_u16_le(buf: &[u8], off: usize) -> Result<u16, PtsError> {
    if off + 2 > buf.len() {
        return Err(PtsError::InvalidArgument("truncated ZIP archive".into()));
    }
    Ok(u16::from_le_bytes([buf[off], buf[off + 1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Result<u32, PtsError> {
    if off + 4 > buf.len() {
        return Err(PtsError::InvalidArgument("truncated ZIP archive".into()));
    }
    Ok(u32::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
    ]))
}

/// Decodes and validates a `.skill` ZIP archive (Store method 0), enforcing strict path
/// whitelisting, size caps, and CRC-32 integrity checks.
pub fn read_zip_store(bytes: &[u8]) -> Result<Vec<ArchiveEntry>, PtsError> {
    if bytes.len() < 22 {
        return Err(PtsError::InvalidArgument(
            "invalid .skill file (too small)".into(),
        ));
    }
    // Locate End of Central Directory (EOCD) signature scanning backwards.
    let search_start = bytes.len().saturating_sub(65_557);
    let mut eocd_pos = None;
    let mut pos = bytes.len() - 22;
    loop {
        if &bytes[pos..pos + 4] == b"PK\x05\x06" {
            eocd_pos = Some(pos);
            break;
        }
        if pos <= search_start {
            break;
        }
        pos -= 1;
    }
    let eocd = eocd_pos.ok_or_else(|| {
        PtsError::InvalidArgument("invalid .skill archive: missing ZIP EOCD header".into())
    })?;

    let entry_count = usize::from(read_u16_le(bytes, eocd + 10)?);
    let cd_size = read_u32_le(bytes, eocd + 12)? as usize;
    let cd_offset = read_u32_le(bytes, eocd + 16)? as usize;

    if entry_count > MAX_ARCHIVE_ENTRIES {
        return Err(PtsError::InvalidArgument(format!(
            ".skill archive contains too many files ({entry_count})"
        )));
    }
    if cd_offset.saturating_add(cd_size) > bytes.len() {
        return Err(PtsError::InvalidArgument(
            "corrupted .skill archive: central directory out of bounds".into(),
        ));
    }

    let mut entries = Vec::with_capacity(entry_count);
    let mut seen = HashSet::new();
    let mut total_bytes = 0usize;
    let mut cursor = cd_offset;

    for _ in 0..entry_count {
        if cursor + 46 > bytes.len() || &bytes[cursor..cursor + 4] != b"PK\x01\x02" {
            return Err(PtsError::InvalidArgument(
                "corrupted .skill archive: invalid central directory entry".into(),
            ));
        }
        let method = read_u16_le(bytes, cursor + 10)?;
        if method != 0 {
            return Err(PtsError::InvalidArgument(format!(
                "unsupported ZIP compression method {method} in .skill archive (only Store=0 supported)"
            )));
        }
        let expected_crc = read_u32_le(bytes, cursor + 16)?;
        let comp_size = read_u32_le(bytes, cursor + 20)? as usize;
        let uncomp_size = read_u32_le(bytes, cursor + 24)? as usize;
        let name_len = usize::from(read_u16_le(bytes, cursor + 28)?);
        let extra_len = usize::from(read_u16_le(bytes, cursor + 30)?);
        let comment_len = usize::from(read_u16_le(bytes, cursor + 32)?);
        let local_offset = read_u32_le(bytes, cursor + 42)? as usize;

        if comp_size != uncomp_size || uncomp_size > MAX_ENTRY_BYTES {
            return Err(PtsError::InvalidArgument(
                "invalid or oversized entry in .skill archive".into(),
            ));
        }
        let name_end = cursor + 46 + name_len;
        if name_end > bytes.len() {
            return Err(PtsError::InvalidArgument("truncated filename in ZIP".into()));
        }
        let raw_name = std::str::from_utf8(&bytes[cursor + 46..name_end])
            .map_err(|_| PtsError::InvalidArgument("non-UTF8 filename in .skill archive".into()))?;
        let clean_path = sanitize_archive_path(raw_name)?;
        if !seen.insert(clean_path.clone()) {
            return Err(PtsError::InvalidArgument(format!(
                "duplicate file in .skill archive: {clean_path}"
            )));
        }

        // Read payload via local file header.
        if local_offset + 30 > bytes.len()
            || &bytes[local_offset..local_offset + 4] != b"PK\x03\x04"
        {
            return Err(PtsError::InvalidArgument(
                "corrupted local file header in .skill archive".into(),
            ));
        }
        let local_name_len = usize::from(read_u16_le(bytes, local_offset + 26)?);
        let local_extra_len = usize::from(read_u16_le(bytes, local_offset + 28)?);
        let data_start = local_offset + 30 + local_name_len + local_extra_len;
        let data_end = data_start.saturating_add(uncomp_size);
        if data_end > bytes.len() {
            return Err(PtsError::InvalidArgument(
                "truncated file data in .skill archive".into(),
            ));
        }
        total_bytes = total_bytes.saturating_add(uncomp_size);
        if total_bytes > MAX_TOTAL_BYTES {
            return Err(PtsError::InvalidArgument(
                ".skill archive exceeds 64 MB safety cap".into(),
            ));
        }

        let payload = bytes[data_start..data_end].to_vec();
        let actual_crc = crc32_ieee(&payload);
        if actual_crc != expected_crc {
            return Err(PtsError::InvalidArgument(format!(
                "CRC-32 mismatch for {clean_path} (file may be corrupted)"
            )));
        }
        entries.push(ArchiveEntry {
            path: clean_path,
            bytes: payload,
        });
        cursor = name_end + extra_len + comment_len;
    }

    if !entries.iter().any(|e| e.path == "skill.json") {
        return Err(PtsError::InvalidArgument(
            "invalid .skill archive: missing skill.json".into(),
        ));
    }

    Ok(entries)
}

/// Scrubs Windows user paths (`C:\Users\<name>`), API keys (`sk-...`, `ghp_...`, `AKIA...`),
/// emails, and 11-digit mainland China mobile numbers from `input`.
/// Returns `(scrubbed_string, replacements_made)`.
pub fn redact_sensitive_string(input: &str) -> (String, usize) {
    let mut text = input.to_string();
    let mut count = 0usize;

    // 1. Windows user profile path: `X:\Users\<username>` or `X:/Users/<username>`
    let (next, c1) = redact_windows_user_paths(&text);
    text = next;
    count += c1;

    // 2. API keys / tokens (`sk-...`, `ghp_...`, `AKIA...`)
    let (next, c2) = redact_prefixed_tokens(&text);
    text = next;
    count += c2;

    // 3. Email addresses
    let (next, c3) = redact_emails(&text);
    text = next;
    count += c3;

    // 4. 11-digit mobile numbers (`1[3-9]xxxxxxxxx`)
    let (next, c4) = redact_cn_phones(&text);
    text = next;
    count += c4;

    (text, count)
}

fn redact_windows_user_paths(input: &str) -> (String, usize) {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    let mut i = 0usize;
    let bytes = input.as_bytes();

    while i < bytes.len() {
        let rest_lower = &lower[i..];
        let matched_sep = if rest_lower.starts_with(":\\users\\") {
            Some('\\')
        } else if rest_lower.starts_with(":/users/") {
            Some('/')
        } else {
            None
        };
        if let Some(sep) = matched_sep {
            if i > 0 && bytes[i - 1].is_ascii_alphabetic() {
                let prefix_len = 8; // `:\users\`
                out.push_str(&input[i..i + prefix_len]);
                let name_start = i + prefix_len;
                let mut name_end = name_start;
                while name_end < bytes.len()
                    && bytes[name_end] != b'\\'
                    && bytes[name_end] != b'/'
                    && !bytes[name_end].is_ascii_whitespace()
                    && bytes[name_end] != b'"'
                    && bytes[name_end] != b'\''
                {
                    name_end += 1;
                }
                let username = &input[name_start..name_end];
                if !username.is_empty() && username != "<USER>" {
                    out.push_str("<USER>");
                    count += 1;
                } else {
                    out.push_str(username);
                }
                let _ = sep;
                i = name_end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, count)
}

fn redact_prefixed_tokens(input: &str) -> (String, usize) {
    const PREFIXES: &[(&str, usize)] = &[("sk-", 14), ("ghp_", 16), ("AKIA", 16), ("Bearer ", 20)];
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    let mut i = 0usize;

    while i < input.len() {
        let rest = &input[i..];
        let mut matched = None;
        for &(prefix, min_len) in PREFIXES {
            if rest.starts_with(prefix) {
                let tok_start = i + prefix.len();
                let mut tok_end = tok_start;
                for ch in input[tok_start..].chars() {
                    if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                        tok_end += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                if tok_end - tok_start >= min_len {
                    matched = Some((prefix, tok_end));
                    break;
                }
            }
        }
        if let Some((prefix, tok_end)) = matched {
            if prefix == "Bearer " {
                out.push_str("Bearer <REDACTED_TOKEN>");
            } else {
                out.push_str("<REDACTED_KEY>");
            }
            count += 1;
            i = tok_end;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, count)
}

fn is_email_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn redact_emails(input: &str) -> (String, usize) {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if is_email_char(bytes[i]) {
            let start = i;
            while i < bytes.len() && is_email_char(bytes[i]) {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b'@' && i > start {
                let at = i;
                i += 1;
                let dom_start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'-')) {
                    i += 1;
                }
                let domain = &input[dom_start..i];
                if let Some(dot) = domain.rfind('.') {
                    if dot > 0 && domain.len() - dot >= 3 {
                        out.push_str("<REDACTED_EMAIL>");
                        count += 1;
                        let _ = at;
                        continue;
                    }
                }
            }
            out.push_str(&input[start..i]);
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, count)
}

fn redact_cn_phones(input: &str) -> (String, usize) {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let run = &bytes[start..i];
            if run.len() == 11 && run[0] == b'1' && (b'3'..=b'9').contains(&run[1]) {
                out.push_str("<REDACTED_PHONE>");
                count += 1;
            } else {
                out.push_str(&input[start..i]);
            }
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, count)
}

/// Produces a privacy-redacted clone of `pkg` and re-rendered `SKILL.md` safe for sharing.
pub fn redact_skill_for_share(pkg: &SkillPackage, opts: RedactOptions) -> RedactedSkill {
    let mut clean = pkg.clone();
    let mut redacted_count = 0usize;

    let explicit_rules: HashSet<String> = pkg
        .privacy
        .redact_on_share
        .iter()
        .map(|r| r.trim().to_ascii_lowercase())
        .collect();

    if opts.redact_sensitive_text {
        let (d, c) = redact_sensitive_string(&clean.description);
        clean.description = d;
        redacted_count += c;

        for inp in &mut clean.inputs {
            if let Some(ex) = inp.example.take() {
                let (s, c) = redact_sensitive_string(&ex);
                redacted_count += c;
                inp.example = Some(s);
            }
            if let Some(def) = inp.default_value.take() {
                let (s, c) = redact_sensitive_string(&def);
                redacted_count += c;
                inp.default_value = Some(s);
            }
        }
    }

    for step in &mut clean.steps {
        let step_rule = format!("{}.typed_value", step.id.to_ascii_lowercase());
        let force_redact_typed = explicit_rules.contains(&step_rule);

        if let StepAction::TypeText { text } = &mut step.action {
            if force_redact_typed {
                if text != "<REDACTED_PASSWORD>" && text != "<REDACTED>" {
                    *text = "<REDACTED>".into();
                    redacted_count += 1;
                }
            } else if opts.redact_sensitive_text {
                let (s, c) = redact_sensitive_string(text);
                *text = s;
                redacted_count += c;
            }
        }

        if opts.redact_sensitive_text {
            let (intent, c) = redact_sensitive_string(&step.intent);
            step.intent = intent;
            redacted_count += c;

            if let Some(note) = step.spoken_note.take() {
                let (s, c) = redact_sensitive_string(&note);
                redacted_count += c;
                step.spoken_note = Some(s);
            }
            if let Some(loc) = &mut step.locator {
                if let Some(tp) = loc.app.title_pattern.take() {
                    let (s, c) = redact_sensitive_string(&tp);
                    redacted_count += c;
                    loc.app.title_pattern = Some(s);
                }
                if let Some(ocr) = loc.visual.ocr_text.take() {
                    let (s, c) = redact_sensitive_string(&ocr);
                    redacted_count += c;
                    loc.visual.ocr_text = Some(s);
                }
                if let Some(uia) = &mut loc.uia {
                    if let Some(name) = uia.name.take() {
                        let (s, c) = redact_sensitive_string(&name);
                        redacted_count += c;
                        uia.name = Some(s);
                    }
                }
            }
        }
    }

    let markdown = render_skill_markdown(&clean);
    RedactedSkill {
        package: clean,
        markdown,
        redacted_count,
    }
}
