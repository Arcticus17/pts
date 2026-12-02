pub mod registry;
pub mod runner;
pub mod server;

pub use registry::{
    ConfirmCheckpoint, McpRegistryConfig, RegisteredSkill, discover_skills, resolve_llm_config,
    sanitize_mcp_tool_name, skill_to_mcp_tool,
};
pub use runner::{
    PendingConfirmationInfo, RunSkillRequest, SkillExecutor, SkillRunReport, StepExecutionLog,
    WindowsSkillExecutor,
};
pub use server::McpServer;

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};

    use pts_core::{
        MouseButton, PrivacyPolicy, SCHEMA_VERSION, SafetyLevel, SkillInput, SkillPackage,
        SkillStep, StepAction,
    };
    use serde_json::{Value, json};

    use crate::registry::{McpRegistryConfig, RegisteredSkill, sanitize_mcp_tool_name};
    use crate::runner::{
        PendingConfirmationInfo, RunSkillRequest, SkillExecutor, SkillRunReport, StepExecutionLog,
    };
    use crate::server::McpServer;

    struct MockExecutor {
        recorded: Arc<Mutex<Vec<(String, RunSkillRequest)>>>,
    }

    impl SkillExecutor for MockExecutor {
        fn execute(
            &self,
            reg: &RegisteredSkill,
            req: &RunSkillRequest,
            _cfg: &McpRegistryConfig,
        ) -> Result<SkillRunReport, String> {
            self.recorded
                .lock()
                .unwrap()
                .push((reg.package.id.clone(), req.clone()));

            if !req.dry_run && !req.approve_confirmations && !reg.checkpoints.is_empty() {
                return Ok(SkillRunReport {
                    status: "confirmation_required".into(),
                    skill_id: reg.package.id.clone(),
                    skill_name: reg.package.name.clone(),
                    dry_run: false,
                    total_steps: reg.package.steps.len(),
                    executed_steps: 0,
                    elapsed_ms: 1,
                    summary: "blocked by red-light checkpoint".into(),
                    steps: Vec::new(),
                    pending_confirmations: reg
                        .checkpoints
                        .iter()
                        .map(|c| PendingConfirmationInfo {
                            step_id: c.step_id.clone(),
                            intent: c.intent.clone(),
                            reason: c.reason.clone(),
                        })
                        .collect(),
                });
            }

            Ok(SkillRunReport {
                status: "ok".into(),
                skill_id: reg.package.id.clone(),
                skill_name: reg.package.name.clone(),
                dry_run: req.dry_run,
                total_steps: reg.package.steps.len(),
                executed_steps: reg.package.steps.len(),
                elapsed_ms: 12,
                summary: "mock executed".into(),
                steps: vec![StepExecutionLog {
                    step_id: "step-01".into(),
                    intent: "mock".into(),
                    tier: "Tier1·UIA".into(),
                    confidence: 1.0,
                    latency_ms: 12,
                    detail: "ok".into(),
                }],
                pending_confirmations: Vec::new(),
            })
        }
    }

    fn make_temp_skills_root() -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join(format!("test-mcp-{stamp}"));
        fs::create_dir_all(&root).unwrap();

        let skill_dir = root.join("send-weekly-report");
        fs::create_dir_all(&skill_dir).unwrap();
        let pkg = SkillPackage {
            schema_version: SCHEMA_VERSION,
            id: "send-weekly-report".into(),
            name: "发送周报".into(),
            description: "打开工作群并发送本周进度".into(),
            inputs: vec![SkillInput {
                key: "summary_text".into(),
                label: "周报摘要".into(),
                input_type: "string".into(),
                example: Some("本周完成 M3 里程碑".into()),
                default_value: Some("本周进展顺利".into()),
            }],
            steps: vec![
                SkillStep {
                    id: "step-01".into(),
                    intent: "输入周报内容".into(),
                    spoken_note: None,
                    action: StepAction::TypeText {
                        text: "{{summary_text}}".into(),
                    },
                    locator: None,
                    safety: SafetyLevel::Safe,
                },
                SkillStep {
                    id: "step-02".into(),
                    intent: "点击发送".into(),
                    spoken_note: None,
                    action: StepAction::Click {
                        button: MouseButton::Left,
                    },
                    locator: None,
                    safety: SafetyLevel::ConfirmBefore {
                        reason: "发送消息不可撤回".into(),
                    },
                },
            ],
            privacy: PrivacyPolicy::default(),
        };
        fs::write(
            skill_dir.join("skill.json"),
            serde_json::to_string_pretty(&pkg).unwrap(),
        )
        .unwrap();
        root
    }

    #[test]
    fn tool_name_sanitizer_enforces_mcp_charset_and_length() {
        assert_eq!(sanitize_mcp_tool_name("skill-1732"), "run_skill_skill-1732");
        assert_eq!(sanitize_mcp_tool_name("发送 周报 / v1"), "run_skill_v1");
        assert_eq!(sanitize_mcp_tool_name("纯中文技能"), "run_skill_unnamed");
        let long = "a".repeat(120);
        assert!(sanitize_mcp_tool_name(&long).len() <= 64);
    }

    #[test]
    fn mcp_handshake_tools_resources_and_red_light_guardrail() {
        let root = make_temp_skills_root();
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let cfg = McpRegistryConfig {
            explicit_skills_dir: Some(root.clone()),
            explicit_settings_path: None,
            include_default_roots: false,
        };
        let server = McpServer::new(
            cfg,
            MockExecutor {
                recorded: Arc::clone(&recorded),
            },
        );

        // 1. Initialize handshake
        let init_raw = server
            .handle_message(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": { "protocolVersion": "2025-03-26" }
                })
                .to_string(),
            )
            .expect("initialize response");
        let init: Value = serde_json::from_str(&init_raw).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], "pts-mcp");

        // 2. Notification produces no output
        assert!(
            server
                .handle_message(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .is_none()
        );

        // 3. tools/list returns 3 built-in tools + 1 dynamic skill tool with typed input schema
        let list_raw = server
            .handle_message(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#)
            .unwrap();
        let list: Value = serde_json::from_str(&list_raw).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 4);
        let dyn_tool = tools
            .iter()
            .find(|t| t["name"] == "run_skill_send-weekly-report")
            .expect("dynamic skill tool");
        assert!(dyn_tool["inputSchema"]["properties"]["summary_text"].is_object());
        assert!(dyn_tool["description"].as_str().unwrap().contains("红灯确认点"));

        // 4. Calling dynamic skill WITHOUT approve_confirmations is blocked safely
        let blocked_raw = server
            .handle_message(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "tools/call",
                    "params": {
                        "name": "run_skill_send-weekly-report",
                        "arguments": { "summary_text": "Hello M3" }
                    }
                })
                .to_string(),
            )
            .unwrap();
        let blocked: Value = serde_json::from_str(&blocked_raw).unwrap();
        assert_eq!(blocked["result"]["isError"], true);
        let blocked_text = blocked["result"]["content"][0]["text"].as_str().unwrap();
        assert!(blocked_text.contains("confirmation_required"));

        // 5. Calling WITH approve_confirmations=true succeeds and forwards vars
        let ok_raw = server
            .handle_message(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 4,
                    "method": "tools/call",
                    "params": {
                        "name": "run_skill_send-weekly-report",
                        "arguments": {
                            "summary_text": "Hello M3",
                            "approve_confirmations": true
                        }
                    }
                })
                .to_string(),
            )
            .unwrap();
        let ok_val: Value = serde_json::from_str(&ok_raw).unwrap();
        assert_eq!(ok_val["result"]["isError"], false);

        // 6. resources/list & resources/read return SKILL.md
        let res_list_raw = server
            .handle_message(r#"{"jsonrpc":"2.0","id":5,"method":"resources/list","params":{}}"#)
            .unwrap();
        let res_list: Value = serde_json::from_str(&res_list_raw).unwrap();
        assert_eq!(res_list["result"]["resources"].as_array().unwrap().len(), 2);

        let read_raw = server
            .handle_message(
                &json!({
                    "jsonrpc": "2.0",
                    "id": 6,
                    "method": "resources/read",
                    "params": { "uri": "pts://skills/send-weekly-report/SKILL.md" }
                })
                .to_string(),
            )
            .unwrap();
        let read_val: Value = serde_json::from_str(&read_raw).unwrap();
        let md = read_val["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(md.contains("# 发送周报"));

        let calls = recorded.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].1.vars.get("summary_text").map(String::as_str), Some("Hello M3"));
        assert!(calls[1].1.approve_confirmations);

        let _ = fs::remove_dir_all(&root);
    }
}
