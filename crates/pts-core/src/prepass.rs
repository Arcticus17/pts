use serde::{Deserialize, Serialize};

use crate::capture::{RawEvent, RawKeyEvent, SpeechSegment, is_high_risk_label};
use crate::skill::{
    LocatorBundle, MouseButton, PrivacyPolicy, SCHEMA_VERSION, SafetyLevel, SkillPackage,
    SkillStep, StepAction,
};

/// Tuning parameters for Stage 1 deterministic pre-pass.
#[derive(Debug, Clone, Copy)]
pub struct PrepassConfig {
    pub double_click_max_ms: u64,
    pub double_click_max_px: i32,
    pub type_merge_gap_ms: u64,
    pub min_visual_change_for_blank_click: f32,
}

impl Default for PrepassConfig {
    fn default() -> Self {
        Self {
            double_click_max_ms: 400,
            double_click_max_px: 6,
            type_merge_gap_ms: 1200,
            min_visual_change_for_blank_click: 0.008,
        }
    }
}

/// Cleaned, semantically atomic action step produced by Stage 1 pre-pass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CleanedStep {
    pub id: String,
    pub t_ms: u64,
    pub app: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    pub intent: String,
    pub action: StepAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<LocatorBundle>,
    #[serde(default)]
    pub safety: SafetyLevel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_id: Option<String>,
    #[serde(default)]
    pub redacted_password: bool,
}

/// Output and statistics of Stage 1 deterministic pre-pass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrepassResult {
    pub steps: Vec<CleanedStep>,
    pub dropped_noop_clicks: usize,
    pub merged_double_clicks: usize,
    pub merged_keystrokes: usize,
    pub redacted_passwords: usize,
}

impl PrepassResult {
    /// Converts cleaned pre-pass steps into a draft `SkillPackage`.
    pub fn to_skill_package(&self, id: &str, name: &str, created_at_iso: &str) -> SkillPackage {
        let mut redact_on_share = Vec::new();
        let steps = self
            .steps
            .iter()
            .enumerate()
            .map(|(idx, s)| {
                let step_id = format!("step-{:02}", idx + 1);
                if s.redacted_password {
                    redact_on_share.push(format!("{step_id}.typed_value"));
                }
                SkillStep {
                    id: step_id,
                    intent: s.intent.clone(),
                    spoken_note: None,
                    action: s.action.clone(),
                    locator: s.locator.clone(),
                    safety: s.safety.clone(),
                }
            })
            .collect();

        SkillPackage {
            schema_version: SCHEMA_VERSION,
            id: id.to_string(),
            name: name.to_string(),
            description: format!(
                "由 PTS 在 {} 录制并经 Stage 1 预清洗生成的 {} 步桌面操作技能。",
                created_at_iso,
                self.steps.len()
            ),
            inputs: Vec::new(),
            outputs: Vec::new(),
            steps,
            workflow: None,
            privacy: PrivacyPolicy { redact_on_share },
        }
    }
}

/// Aligns transcribed `SpeechSegment` narrations onto the nearest `SkillPackage` step's
/// `spoken_note` by monotonic timestamp proximity so voice notes appear immediately after
/// recording (even before 1-shot LLM compilation).
pub fn attach_speech_to_skill(
    pkg: &mut SkillPackage,
    prepass: &PrepassResult,
    speech: &[SpeechSegment],
) {
    if pkg.steps.is_empty() || speech.is_empty() || prepass.steps.is_empty() {
        return;
    }
    let count = pkg.steps.len().min(prepass.steps.len());
    for seg in speech {
        let trimmed = seg.text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mid_ms = seg.start_ms.saturating_add(seg.end_ms) / 2;
        let mut best_idx = 0usize;
        let mut best_dist = u64::MAX;
        for (i, step) in prepass.steps.iter().take(count).enumerate() {
            let dist = step.t_ms.abs_diff(mid_ms);
            if dist < best_dist {
                best_dist = dist;
                best_idx = i;
            }
        }
        let slot = &mut pkg.steps[best_idx].spoken_note;
        match slot {
            Some(existing) if !existing.trim().is_empty() => {
                if !existing.contains(trimmed) {
                    existing.push('；');
                    existing.push_str(trimmed);
                }
            }
            _ => {
                *slot = Some(trimmed.to_string());
            }
        }
    }

    if let Some(wf) = &mut pkg.workflow {
        for step in &pkg.steps {
            for node in &mut wf.nodes {
                if let crate::workflow::NodeKind::UiAction { step: wf_step } = &mut node.kind {
                    if wf_step.id == step.id {
                        wf_step.spoken_note = step.spoken_note.clone();
                    }
                }
            }
        }
    }
}

fn is_printable_single_key(key: &RawKeyEvent) -> Option<&str> {
    let has_chord_mod = key
        .modifiers
        .iter()
        .any(|m| matches!(m.as_str(), "Ctrl" | "Alt" | "Win"));
    if has_chord_mod {
        return None;
    }
    let text = key.text.as_deref()?;
    if text.chars().count() == 1 && !text.chars().all(char::is_control) {
        Some(text)
    } else {
        None
    }
}

fn is_backspace(key: &RawKeyEvent) -> bool {
    key.modifiers.is_empty() && (key.vk == 0x08 || key.text.as_deref() == Some("Backspace"))
}

fn hotkey_name(key: &RawKeyEvent) -> Option<Vec<String>> {
    let main = key.text.as_deref().filter(|s| !s.is_empty())?;
    let mut keys = key.modifiers.clone();
    keys.push(main.to_string());
    Some(keys)
}

struct PendingTyping {
    t_ms: u64,
    last_t_ms: u64,
    app: String,
    window_title: Option<String>,
    buf: String,
    key_count: usize,
    is_password: bool,
}

fn flush_typing(
    pending: &mut Option<PendingTyping>,
    out: &mut Vec<CleanedStep>,
    merged_keystrokes: &mut usize,
    redacted_passwords: &mut usize,
) {
    let Some(t) = pending.take() else {
        return;
    };
    if t.key_count == 0 {
        return;
    }
    if t.is_password {
        *redacted_passwords += 1;
        let step_num = out.len() + 1;
        out.push(CleanedStep {
            id: format!("ev_key_{step_num:02}"),
            t_ms: t.t_ms,
            app: t.app.clone(),
            window_title: t.window_title,
            intent: format!("在 {} 的密码框中输入凭据（已自动脱敏）", t.app),
            action: StepAction::TypeText {
                text: "<REDACTED_PASSWORD>".to_string(),
            },
            locator: None,
            safety: SafetyLevel::ConfirmBefore {
                reason: "涉及密码输入，回放时需人工确认或使用本地凭据".into(),
            },
            evidence_id: None,
            redacted_password: true,
        });
        return;
    }
    if t.buf.is_empty() {
        return;
    }
    if t.key_count > 1 {
        *merged_keystrokes += t.key_count - 1;
    }
    let step_num = out.len() + 1;
    let preview = if t.buf.chars().count() > 32 {
        format!("{}…", t.buf.chars().take(32).collect::<String>())
    } else {
        t.buf.clone()
    };
    out.push(CleanedStep {
        id: format!("ev_key_{step_num:02}"),
        t_ms: t.t_ms,
        app: t.app.clone(),
        window_title: t.window_title,
        intent: format!("在 {} 中输入「{}」", t.app, preview),
        action: StepAction::TypeText { text: t.buf },
        locator: None,
        safety: SafetyLevel::Safe,
        evidence_id: None,
        redacted_password: false,
    });
}

/// Runs Stage 1 deterministic pre-pass over a raw input stream:
/// - merges consecutive left-clicks into `DoubleClick`
/// - drops blank blackbox clicks that caused no visual change (unless followed by typing)
/// - merges printable keystrokes into `TypeText` (handling `Backspace`)
/// - redacts any keystrokes in password fields to `<REDACTED_PASSWORD>`
pub fn run_prepass(events: &[RawEvent], config: &PrepassConfig) -> PrepassResult {
    let mut steps: Vec<CleanedStep> = Vec::new();
    let mut dropped_noop_clicks = 0usize;
    let mut merged_double_clicks = 0usize;
    let mut merged_keystrokes = 0usize;
    let mut redacted_passwords = 0usize;

    let mut pending_typing: Option<PendingTyping> = None;
    let mut last_click_step_idx: usize = 0;
    let mut idx = 0usize;

    while idx < events.len() {
        match &events[idx] {
            RawEvent::TextCommit(commit) => {
                flush_typing(
                    &mut pending_typing,
                    &mut steps,
                    &mut merged_keystrokes,
                    &mut redacted_passwords,
                );
                if commit.is_password_field {
                    // Password already redacted during typing flush; never emit plaintext.
                    idx += 1;
                    continue;
                }
                let committed = commit.text.trim();
                if committed.is_empty() {
                    idx += 1;
                    continue;
                }
                // Replace raw IME/Pinyin typing & intermediate Enter/Backspace steps on the
                // same app since the last click with the single real committed text.
                let mut replace_start = steps.len();
                let mut replaced_t_ms = commit.t_ms;
                while replace_start > last_click_step_idx {
                    let prev = &steps[replace_start - 1];
                    if !prev.app.eq_ignore_ascii_case(&commit.app_process) || prev.redacted_password {
                        break;
                    }
                    let is_ime_noise = match &prev.action {
                        StepAction::TypeText { .. } => true,
                        StepAction::Hotkey { keys, .. }
                            if keys.len() == 1
                                && matches!(keys[0].as_str(), "Enter" | "Backspace" | "Space") =>
                        {
                            true
                        }
                        _ => false,
                    };
                    if is_ime_noise {
                        replaced_t_ms = prev.t_ms;
                        replace_start -= 1;
                    } else {
                        break;
                    }
                }
                if replace_start < steps.len() {
                    steps.truncate(replace_start);
                }
                let preview = if committed.chars().count() > 32 {
                    format!("{}…", committed.chars().take(32).collect::<String>())
                } else {
                    committed.to_string()
                };
                let step_num = steps.len() + 1;
                steps.push(CleanedStep {
                    id: format!("ev_text_{step_num:02}"),
                    t_ms: replaced_t_ms,
                    app: commit.app_process.clone(),
                    window_title: commit.window_title.clone(),
                    intent: format!("在 {} 中输入「{}」", commit.app_process, preview),
                    action: StepAction::TypeText {
                        text: committed.to_string(),
                    },
                    locator: None,
                    safety: SafetyLevel::Safe,
                    evidence_id: None,
                    redacted_password: false,
                });
            }
            RawEvent::Click(click) => {
                flush_typing(
                    &mut pending_typing,
                    &mut steps,
                    &mut merged_keystrokes,
                    &mut redacted_passwords,
                );

                // Check for double-click merge with the immediately following click.
                let mut is_double = false;
                if click.button == MouseButton::Left && idx + 1 < events.len() {
                    if let RawEvent::Click(next_click) = &events[idx + 1] {
                        let dt = next_click.t_ms.saturating_sub(click.t_ms);
                        let dx = (next_click.x - click.x).abs();
                        let dy = (next_click.y - click.y).abs();
                        if next_click.button == MouseButton::Left
                            && dt <= config.double_click_max_ms
                            && dx <= config.double_click_max_px
                            && dy <= config.double_click_max_px
                            && next_click
                                .locator
                                .app
                                .process
                                .eq_ignore_ascii_case(&click.locator.app.process)
                        {
                            is_double = true;
                            merged_double_clicks += 1;
                            idx += 1; // consume the second click
                        }
                    }
                }

                // Never drop a click that immediately focuses a field before typing.
                let followed_by_typing = idx + 1 < events.len()
                    && matches!(&events[idx + 1], RawEvent::Key(k) if k.t_ms.saturating_sub(click.t_ms) <= 2_000);

                // Drop stray blank clicks that caused no measurable visual change.
                if !is_double
                    && !followed_by_typing
                    && click.blackbox_detected
                    && click
                        .post_change_ratio
                        .is_some_and(|r| r < config.min_visual_change_for_blank_click)
                {
                    dropped_noop_clicks += 1;
                    idx += 1;
                    continue;
                }

                let label = click
                    .locator
                    .uia
                    .as_ref()
                    .and_then(|u| u.name.as_deref())
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        click
                            .locator
                            .uia
                            .as_ref()
                            .map(|u| format!("<{}>", u.control_type))
                    })
                    .unwrap_or_else(|| "目标位置".to_string());

                let verb = if is_double { "双击" } else { "点击" };
                let intent = format!("在 {} 中{}「{}」", click.locator.app.process, verb, label);
                let safety = if is_high_risk_label(&label) {
                    SafetyLevel::ConfirmBefore {
                        reason: format!("检测到高风险按钮「{label}」，执行前需确认"),
                    }
                } else {
                    SafetyLevel::Safe
                };

                steps.push(CleanedStep {
                    id: click.id.clone(),
                    t_ms: click.t_ms,
                    app: click.locator.app.process.clone(),
                    window_title: click.locator.app.title_pattern.clone(),
                    intent,
                    action: if is_double {
                        StepAction::DoubleClick {
                            button: click.button,
                        }
                    } else {
                        StepAction::Click {
                            button: click.button,
                        }
                    },
                    locator: Some(click.locator.clone()),
                    safety,
                    evidence_id: Some(click.id.clone()),
                    redacted_password: false,
                });
                last_click_step_idx = steps.len();
            }
            RawEvent::Key(key) => {
                if let Some(ch) = is_printable_single_key(key) {
                    let can_append = pending_typing.as_ref().is_some_and(|pt| {
                        pt.app.eq_ignore_ascii_case(&key.app_process)
                            && pt.is_password == key.is_password_field
                            && key.t_ms.saturating_sub(pt.last_t_ms) <= config.type_merge_gap_ms
                    });
                    if !can_append {
                        flush_typing(
                            &mut pending_typing,
                            &mut steps,
                            &mut merged_keystrokes,
                            &mut redacted_passwords,
                        );
                    }
                    let entry = pending_typing.get_or_insert_with(|| PendingTyping {
                        t_ms: key.t_ms,
                        last_t_ms: key.t_ms,
                        app: key.app_process.clone(),
                        window_title: key.window_title.clone(),
                        buf: String::new(),
                        key_count: 0,
                        is_password: key.is_password_field,
                    });
                    if !key.is_password_field {
                        entry.buf.push_str(ch);
                    }
                    entry.key_count += 1;
                    entry.last_t_ms = key.t_ms;
                } else if is_backspace(key) {
                    if let Some(pt) = pending_typing.as_mut() {
                        if pt.app.eq_ignore_ascii_case(&key.app_process)
                            && key.t_ms.saturating_sub(pt.last_t_ms) <= config.type_merge_gap_ms
                        {
                            if !pt.is_password {
                                pt.buf.pop();
                            }
                            pt.last_t_ms = key.t_ms;
                            idx += 1;
                            continue;
                        }
                    }
                    flush_typing(
                        &mut pending_typing,
                        &mut steps,
                        &mut merged_keystrokes,
                        &mut redacted_passwords,
                    );
                    let step_num = steps.len() + 1;
                    steps.push(CleanedStep {
                        id: format!("ev_key_{step_num:02}"),
                        t_ms: key.t_ms,
                        app: key.app_process.clone(),
                        window_title: key.window_title.clone(),
                        intent: format!("在 {} 中按 Backspace", key.app_process),
                        action: StepAction::Hotkey {
                            keys: vec!["Backspace".into()],
                            allow_desktop: false,
                        },
                        locator: None,
                        safety: SafetyLevel::Safe,
                        evidence_id: None,
                        redacted_password: false,
                    });
                } else {
                    flush_typing(
                        &mut pending_typing,
                        &mut steps,
                        &mut merged_keystrokes,
                        &mut redacted_passwords,
                    );
                    if let Some(keys) = hotkey_name(key) {
                        let combo = keys.join("+");
                        let step_num = steps.len() + 1;
                        steps.push(CleanedStep {
                            id: format!("ev_key_{step_num:02}"),
                            t_ms: key.t_ms,
                            app: key.app_process.clone(),
                            window_title: key.window_title.clone(),
                            intent: format!("在 {} 中按快捷键 `{combo}`", key.app_process),
                            action: StepAction::Hotkey {
                                keys,
                                allow_desktop: false,
                            },
                            locator: None,
                            safety: SafetyLevel::Safe,
                            evidence_id: None,
                            redacted_password: false,
                        });
                    }
                }
            }
        }
        idx += 1;
    }

    flush_typing(
        &mut pending_typing,
        &mut steps,
        &mut merged_keystrokes,
        &mut redacted_passwords,
    );

    PrepassResult {
        steps,
        dropped_noop_clicks,
        merged_double_clicks,
        merged_keystrokes,
        redacted_passwords,
    }
}

fn fmt_ts(ms: u64) -> String {
    let total_tenths = ms / 100;
    let mins = total_tenths / 600;
    let secs = (total_tenths % 600) / 10;
    let tenths = total_tenths % 10;
    format!("{mins:02}:{secs:02}.{tenths}")
}

/// Renders an interleaved, low-token timeline of speech segments and cleaned actions
/// ready to feed into the Stage 2 1-shot LLM compiler.
pub fn render_interleaved_timeline(steps: &[CleanedStep], speech: &[SpeechSegment]) -> String {
    enum Item<'a> {
        Speech(&'a SpeechSegment),
        Action(&'a CleanedStep),
    }

    let mut items: Vec<(u64, u8, Item<'_>)> = Vec::with_capacity(steps.len() + speech.len());
    for seg in speech {
        items.push((seg.start_ms, 0, Item::Speech(seg)));
    }
    for step in steps {
        items.push((step.t_ms, 1, Item::Action(step)));
    }
    items.sort_by_key(|(ts, ord, _)| (*ts, *ord));

    let mut out = String::new();
    for (_, _, item) in items {
        match item {
            Item::Speech(seg) => {
                out.push_str(&format!(
                    "[{} - {}] SPEECH \"{}\"\n",
                    fmt_ts(seg.start_ms),
                    fmt_ts(seg.end_ms),
                    seg.text.trim()
                ));
            }
            Item::Action(step) => {
                let tag = step.evidence_id.as_deref().unwrap_or(step.id.as_str());
                let summary = match &step.action {
                    StepAction::Click { .. } => {
                        let uia = step
                            .locator
                            .as_ref()
                            .and_then(|l| l.uia.as_ref())
                            .map(|u| {
                                format!(
                                    "uia=({} {:?})",
                                    u.control_type,
                                    u.name.as_deref().unwrap_or("")
                                )
                            })
                            .unwrap_or_else(|| "uia=(none)".into());
                        format!("CLICK  app={} {uia}", step.app)
                    }
                    StepAction::DoubleClick { .. } => {
                        let uia = step
                            .locator
                            .as_ref()
                            .and_then(|l| l.uia.as_ref())
                            .map(|u| {
                                format!(
                                    "uia=({} {:?})",
                                    u.control_type,
                                    u.name.as_deref().unwrap_or("")
                                )
                            })
                            .unwrap_or_else(|| "uia=(none)".into());
                        format!("DBLCLK app={} {uia}", step.app)
                    }
                    StepAction::TypeText { text } => {
                        format!("TYPE   app={} text={:?}", step.app, text)
                    }
                    StepAction::Hotkey { keys, .. } => {
                        format!("HOTKEY app={} keys={}", step.app, keys.join("+"))
                    }
                    StepAction::Scroll { delta_y } => {
                        format!("SCROLL app={} delta_y={delta_y}", step.app)
                    }
                    StepAction::ExtractValue { target, save_as } => {
                        format!("EXTRACT target={:?} save_as={save_as}", target)
                    }
                    StepAction::Wait { ms } => format!("WAIT   {ms}ms"),
                };
                out.push_str(&format!("[{}] {summary} [{tag}]\n", fmt_ts(step.t_ms)));
            }
        }
    }
    out
}
