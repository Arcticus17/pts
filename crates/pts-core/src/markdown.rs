use crate::skill::{MouseButton, SafetyLevel, SkillPackage, StepAction};
use crate::workflow::NodeKind;

fn format_action(action: &StepAction) -> String {
    match action {
        StepAction::Click { button } => match button {
            MouseButton::Left => "左键点击".to_string(),
            MouseButton::Right => "右键点击".to_string(),
            MouseButton::Middle => "中键点击".to_string(),
        },
        StepAction::DoubleClick { button } => match button {
            MouseButton::Left => "左键双击".to_string(),
            MouseButton::Right => "右键双击".to_string(),
            MouseButton::Middle => "中键双击".to_string(),
        },
        StepAction::TypeText { text } => format!("输入文本 `{text}`"),
        StepAction::Hotkey { keys, .. } => format!("快捷键 `{}`", keys.join("+")),
        StepAction::Scroll { delta_y } => format!("垂直滚动 `{delta_y}`"),
        StepAction::ExtractValue { target, save_as } => {
            format!("读取「{target}」并保存为 `{{{{{save_as}}}}}`")
        }
        StepAction::Wait { ms } => format!("等待 {ms} ms"),
    }
}

/// Renders an open, human-readable & Agent-compatible `SKILL.md` guide.
pub fn render_skill_markdown(pkg: &SkillPackage) -> String {
    let mut out = String::new();
    out.push_str(&format!("# {}\n\n", pkg.name));
    out.push_str(&format!("> Skill ID: `{}` · Schema v{}\n\n", pkg.id, pkg.schema_version));
    out.push_str(&format!("{}\n\n", pkg.description));

    if !pkg.inputs.is_empty() {
        out.push_str("## 参数输入 (Inputs)\n\n");
        out.push_str("| Key | 说明 | 类型 | 默认值 / 示例 |\n");
        out.push_str("| --- | --- | --- | --- |\n");
        for input in &pkg.inputs {
            let sample = input
                .default_value
                .as_deref()
                .or(input.example.as_deref())
                .unwrap_or("-");
            out.push_str(&format!(
                "| `{}` | {} | `{}` | `{}` |\n",
                input.key, input.label, input.input_type, sample
            ));
        }
        out.push('\n');
    }

    out.push_str("## 执行步骤 (Steps)\n\n");
    for (idx, step) in pkg.steps.iter().enumerate() {
        let safety_badge = match &step.safety {
            SafetyLevel::Safe => String::new(),
            SafetyLevel::ConfirmBefore { reason } => format!(" **[红灯确认: {reason}]**"),
        };
        out.push_str(&format!(
            "{}. **{}**（{}）{}\n",
            idx + 1,
            step.intent,
            format_action(&step.action),
            safety_badge
        ));

        if let Some(note) = step.spoken_note.as_deref() {
            out.push_str(&format!("   - 口述备注：{note}\n"));
        }
        if let Some(locator) = &step.locator {
            if let Some(uia) = &locator.uia {
                let name = uia.name.as_deref().unwrap_or("-");
                let aid = uia.automation_id.as_deref().unwrap_or("-");
                let mode = if uia.is_blackbox_pane {
                    "自绘黑盒区（走 Tier 2 视觉）"
                } else {
                    "UIA 语义"
                };
                out.push_str(&format!(
                    "   - 定位：`{}` · `{}` (`name={name}`, `id={aid}`, {mode})\n",
                    locator.app.process, uia.control_type
                ));
            }
            if let Some(ctx) = locator.visual.context_path.as_deref() {
                out.push_str(&format!("\n   ![{}]({})\n", step.id, ctx));
            }
        }
        out.push('\n');
    }

    if let Some(wf) = &pkg.workflow {
        let logic_nodes: Vec<_> = wf
            .nodes
            .iter()
            .filter(|n| {
                !matches!(
                    n.kind,
                    NodeKind::Start { .. } | NodeKind::End { .. } | NodeKind::UiAction { .. }
                )
            })
            .collect();
        if !logic_nodes.is_empty() {
            out.push_str("## 工作流编排节点 (Workflow Nodes)\n\n");
            for node in logic_nodes {
                let kind_tag = match &node.kind {
                    NodeKind::Extract { save_as, .. } => format!("数据提取 → `{{{{{save_as}}}}}`"),
                    NodeKind::Transform { save_as, .. } => format!("变量变换 → `{{{{{save_as}}}}}`"),
                    NodeKind::Condition { branches } => format!("条件分支（{} 路）", branches.len()),
                    NodeKind::Loop { .. } => "循环容器".to_string(),
                    NodeKind::Llm { .. } => "AI 智能处理".to_string(),
                    NodeKind::HumanGate { .. } => "人工介入".to_string(),
                    NodeKind::SubSkill { skill_id, .. } => format!("调用子 Skill `{skill_id}`"),
                    NodeKind::Comment { note } => {
                        if note.trim().is_empty() {
                            "画布注释".to_string()
                        } else {
                            format!("注释说明：{}", note.trim())
                        }
                    }
                    _ => "节点".to_string(),
                };
                out.push_str(&format!("- `{}` **{}** · {kind_tag}\n", node.id, node.label));
            }
            out.push('\n');
        }
    }

    if !pkg.outputs.is_empty() {
        out.push_str("## 工作流输出 (Outputs)\n\n");
        for o in &pkg.outputs {
            out.push_str(&format!("- `{}` ({}) ← `{}`\n", o.key, o.label, o.value_expr));
        }
        out.push('\n');
    }

    out
}
