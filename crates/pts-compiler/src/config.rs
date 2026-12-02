use std::env;

use pts_core::PtsError;

/// OpenAI-compatible BYOK configuration for Stage 2 compilation and Tier 3 vision healing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmConfig {
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub vision_model: Option<String>,
    pub timeout_ms: u64,
}

impl LlmConfig {
    /// Resolves BYOK configuration from standard environment variables.
    ///
    /// Priority:
    /// 1. Explicit `PTS_LLM_BASE_URL` / `PTS_LLM_API_KEY` / `PTS_LLM_MODEL` / `PTS_VLM_MODEL`
    /// 2. Auto-detects `DEEPSEEK_API_KEY` → DeepSeek
    /// 3. Auto-detects `DASHSCOPE_API_KEY` → Qwen (DashScope OpenAI-compatible)
    /// 4. Auto-detects `OPENAI_API_KEY` → OpenAI
    /// 5. Falls back to local Ollama (`http://127.0.0.1:11434/v1`) if `PTS_LLM_LOCAL=1`
    pub fn from_env() -> Result<Self, PtsError> {
        let explicit_url = env::var("PTS_LLM_BASE_URL")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let explicit_key = env::var("PTS_LLM_API_KEY")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let explicit_model = env::var("PTS_LLM_MODEL")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let vision_model = env::var("PTS_VLM_MODEL")
            .ok()
            .filter(|s| !s.trim().is_empty());

        let (base_url, api_key, model) = if let Some(url) = explicit_url {
            (
                url,
                explicit_key,
                explicit_model.unwrap_or_else(|| "deepseek-chat".into()),
            )
        } else if let Some(key) = env::var("DEEPSEEK_API_KEY").ok().filter(|s| !s.trim().is_empty()) {
            (
                "https://api.deepseek.com/v1".into(),
                Some(key),
                explicit_model.unwrap_or_else(|| "deepseek-chat".into()),
            )
        } else if let Some(key) = env::var("DASHSCOPE_API_KEY").ok().filter(|s| !s.trim().is_empty()) {
            (
                "https://dashscope.aliyuncs.com/compatible-mode/v1".into(),
                Some(key),
                explicit_model.unwrap_or_else(|| "qwen-plus".into()),
            )
        } else if let Some(key) = env::var("OPENAI_API_KEY").ok().filter(|s| !s.trim().is_empty()) {
            (
                "https://api.openai.com/v1".into(),
                Some(key),
                explicit_model.unwrap_or_else(|| "gpt-4o-mini".into()),
            )
        } else if env::var("PTS_LLM_LOCAL").as_deref() == Ok("1") {
            (
                "http://127.0.0.1:11434/v1".into(),
                None,
                explicit_model.unwrap_or_else(|| "qwen2.5:7b".into()),
            )
        } else {
            return Err(PtsError::InvalidArgument(
                "未检测到 LLM 配置：请设置 PTS_LLM_API_KEY（或 DEEPSEEK_API_KEY / DASHSCOPE_API_KEY / OPENAI_API_KEY，或 PTS_LLM_LOCAL=1 使用本地 Ollama）".into(),
            ));
        };

        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            model,
            vision_model,
            timeout_ms: 45_000,
        })
    }

    /// Returns the `/chat/completions` endpoint URL.
    pub fn chat_completions_url(&self) -> String {
        if self.base_url.ends_with("/chat/completions") {
            self.base_url.clone()
        } else {
            format!("{}/chat/completions", self.base_url)
        }
    }

    /// Returns the model name to use for Tier 3 vision self-healing.
    pub fn effective_vision_model(&self) -> &str {
        self.vision_model.as_deref().unwrap_or(&self.model)
    }
}
