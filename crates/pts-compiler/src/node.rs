use pts_core::{LlmResponseFormat, PtsError};
use serde_json::{Value, json};

use crate::config::LlmConfig;
use crate::http::{HttpTransport, base64_encode};
use crate::ir::strip_json_fences;

/// Structured outcome returned by executing an `Llm` workflow node.
#[derive(Debug, Clone, PartialEq)]
pub struct LlmNodeOutput {
    pub raw_text: String,
    pub parsed_json: Option<Value>,
    pub model_used: String,
}

/// Calls the configured BYOK OpenAI-compatible chat completions endpoint for a Workflow `Llm` node.
///
/// When `screenshot_png` is provided, sends a multimodal VLM request using `cfg.effective_vision_model()`.
pub fn run_llm_workflow_node(
    transport: &dyn HttpTransport,
    cfg: &LlmConfig,
    system_prompt: &str,
    user_prompt: &str,
    response_format: LlmResponseFormat,
    output_vars: &[String],
    screenshot_png: Option<&[u8]>,
) -> Result<LlmNodeOutput, PtsError> {
    let model_used = if screenshot_png.is_some() {
        cfg.effective_vision_model().to_string()
    } else {
        cfg.model.clone()
    };

    let mut sys_text = if system_prompt.trim().is_empty() {
        "你是 PTS 桌面自动化工作流中的智能节点，请严格依据输入内容简洁、准确地完成任务。".to_string()
    } else {
        system_prompt.trim().to_string()
    };

    if response_format == LlmResponseFormat::JsonSchema {
        let keys_hint = if output_vars.is_empty() {
            "请仅输出合法的 JSON 对象。".to_string()
        } else {
            format!(
                "请仅输出合法的 JSON 对象，必须包含以下字段：{}。",
                output_vars.join(", ")
            )
        };
        if !sys_text.contains("JSON") {
            sys_text.push_str("\n\n");
            sys_text.push_str(&keys_hint);
        }
    }

    let user_content = if let Some(png) = screenshot_png {
        let b64 = base64_encode(png);
        json!([
            {
                "type": "text",
                "text": if user_prompt.trim().is_empty() {
                    "请分析当前屏幕截图并按要求输出。"
                } else {
                    user_prompt
                }
            },
            {
                "type": "image_url",
                "image_url": { "url": format!("data:image/png;base64,{b64}") }
            }
        ])
    } else {
        Value::String(user_prompt.to_string())
    };

    let mut body = json!({
        "model": model_used,
        "temperature": 0.2,
        "messages": [
            { "role": "system", "content": sys_text },
            { "role": "user", "content": user_content }
        ]
    });
    if response_format == LlmResponseFormat::JsonSchema {
        body["response_format"] = json!({ "type": "json_object" });
    }

    let resp_raw = transport.post_json(
        &cfg.chat_completions_url(),
        cfg.api_key.as_deref(),
        &body.to_string(),
        cfg.timeout_ms,
    )?;

    let val: Value = serde_json::from_str(&resp_raw)?;
    let content = val
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            PtsError::CaptureFailed("LLM 节点响应缺少 choices[0].message.content".into())
        })?;

    let trimmed = content.trim().to_string();
    let parsed_json = if response_format == LlmResponseFormat::JsonSchema {
        let cleaned = strip_json_fences(&trimmed);
        let obj: Value = serde_json::from_str(cleaned).map_err(|e| {
            PtsError::CaptureFailed(format!("LLM JSON 解析失败: {e}（原文: {trimmed}）"))
        })?;
        Some(obj)
    } else {
        None
    };

    Ok(LlmNodeOutput {
        raw_text: trimmed,
        parsed_json,
        model_used,
    })
}
