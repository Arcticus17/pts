pub mod config;
pub mod healer;
pub mod http;
pub mod ir;
pub mod node;

pub use config::LlmConfig;
pub use healer::{LocatorPatch, PatchStore, VlmHealResult, heal_with_vlm};
pub use http::{HttpTransport, WinHttpTransport, base64_encode};
pub use ir::{
    CompiledSkillIr, IrStageGroup, IrStep, bind_ir_to_skill, compile_with_llm,
    compile_workflow_incremental,
};
pub use node::{LlmNodeOutput, run_llm_workflow_node};

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pts_core::{
        AppMatch, CleanedStep, LocatorBundle, MouseButton, PrepassResult, PtsError, RectPx,
        RelRect, SafetyLevel, SkillStep, StepAction, UiaLocator, VisualLocator,
    };
    use serde_json::json;

    use crate::config::LlmConfig;
    use crate::healer::{LocatorPatch, PatchStore, heal_with_vlm};
    use crate::http::{HttpTransport, base64_encode, parse_http_url};
    use crate::ir::compile_with_llm;

    struct MockTransport {
        responses: RefCell<Vec<String>>,
    }

    impl MockTransport {
        fn new(responses: Vec<String>) -> Self {
            Self {
                responses: RefCell::new(responses),
            }
        }
    }

    impl HttpTransport for MockTransport {
        fn post_json(
            &self,
            _url: &str,
            _api_key: Option<&str>,
            _body: &str,
            _timeout_ms: u64,
        ) -> Result<String, PtsError> {
            let mut list = self.responses.borrow_mut();
            if list.is_empty() {
                return Err(PtsError::CaptureFailed("no mock response left".into()));
            }
            Ok(list.remove(0))
        }
    }

    fn mock_cfg() -> LlmConfig {
        LlmConfig {
            base_url: "https://api.deepseek.com/v1".into(),
            api_key: Some("test-key".into()),
            model: "deepseek-chat".into(),
            vision_model: Some("gpt-4o".into()),
            timeout_ms: 5000,
        }
    }

    fn sample_prepass() -> PrepassResult {
        PrepassResult {
            steps: vec![
                CleanedStep {
                    id: "ev_01".into(),
                    t_ms: 1000,
                    app: "msedge.exe".into(),
                    window_title: Some("New Tab".into()),
                    intent: "在 msedge.exe 中点击「地址栏」".into(),
                    action: StepAction::Click {
                        button: MouseButton::Left,
                    },
                    locator: Some(LocatorBundle {
                        app: AppMatch {
                            process: "msedge.exe".into(),
                            title_pattern: Some("New Tab".into()),
                            class_name: None,
                        },
                        uia: Some(UiaLocator {
                            control_type: "Edit".into(),
                            name: Some("地址和搜索栏".into()),
                            automation_id: Some("address-bar".into()),
                            class_name: None,
                            aria_role: None,
                            ancestors: vec!["Toolbar".into()],
                            is_blackbox_pane: false,
                        }),
                        visual: VisualLocator {
                            ocr_text: None,
                            crop_path: Some("assets/step-01-crop.png".into()),
                            context_path: Some("assets/step-01-context.png".into()),
                            rel_rect: RelRect {
                                x: 0.2,
                                y: 0.05,
                                width: 0.4,
                                height: 0.04,
                            },
                        },
                    }),
                    safety: SafetyLevel::Safe,
                    evidence_id: Some("ev_01".into()),
                    redacted_password: false,
                },
                CleanedStep {
                    id: "ev_text_02".into(),
                    t_ms: 2000,
                    app: "msedge.exe".into(),
                    window_title: Some("New Tab".into()),
                    intent: "在 msedge.exe 中输入「go语言教程」".into(),
                    action: StepAction::TypeText {
                        text: "go语言教程".into(),
                    },
                    locator: None,
                    safety: SafetyLevel::Safe,
                    evidence_id: None,
                    redacted_password: false,
                },
                CleanedStep {
                    id: "ev_03".into(),
                    t_ms: 3000,
                    app: "msedge.exe".into(),
                    window_title: Some("New Tab".into()),
                    intent: "在 msedge.exe 中点击「发送」".into(),
                    action: StepAction::Click {
                        button: MouseButton::Left,
                    },
                    locator: None,
                    safety: SafetyLevel::ConfirmBefore {
                        reason: "检测到高风险按钮「发送」".into(),
                    },
                    evidence_id: Some("ev_03".into()),
                    redacted_password: false,
                },
            ],
            dropped_noop_clicks: 0,
            merged_double_clicks: 0,
            merged_keystrokes: 4,
            redacted_passwords: 0,
        }
    }

    #[test]
    fn base64_and_url_parser_work() {
        assert_eq!(base64_encode(b"PTS"), "UFRT");
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
        let u = parse_http_url("https://api.deepseek.com/v1/chat/completions").unwrap();
        assert!(u.https);
        assert_eq!(u.host, "api.deepseek.com");
        assert_eq!(u.port, 443);
        assert_eq!(u.path, "/v1/chat/completions");

        let local = parse_http_url("http://127.0.0.1:11434/v1/chat/completions").unwrap();
        assert!(!local.https);
        assert_eq!(local.port, 11434);
    }

    #[test]
    fn compiler_repairs_invalid_var_and_preserves_locators_and_safety_redlight() {
        // Attempt 1 has an undeclared {{missing_var}}; Attempt 2 fixes it and tries to downgrade safety -> must stay ConfirmBefore!
        let bad_ir = json!({
            "name": "搜索教程",
            "description": "打开 Edge 搜索指定教程",
            "inputs": [],
            "steps": [
                { "source_event_id": "ev_01", "intent": "点击地址栏" },
                { "source_event_id": "ev_text_02", "intent": "输入关键词", "action": { "type": "type_text", "text": "{{missing_var}}" } }
            ]
        });
        let good_ir = json!({
            "name": "Edge 关键词搜索",
            "description": "在 Edge 地址栏输入自定义关键词并发送",
            "inputs": [
                { "key": "query", "label": "搜索词", "type": "text", "example": "go语言教程" }
            ],
            "steps": [
                { "source_event_id": "ev_01", "intent": "点击浏览器地址栏" },
                { "source_event_id": "ev_text_02", "intent": "输入搜索关键词", "action": { "type": "type_text", "text": "{{query}}" } },
                { "source_event_id": "ev_03", "intent": "点击发送按钮", "safety": { "level": "safe" } }
            ]
        });
        let transport = MockTransport::new(vec![
            json!({ "choices": [{ "message": { "content": bad_ir.to_string() } }] }).to_string(),
            json!({ "choices": [{ "message": { "content": good_ir.to_string() } }] }).to_string(),
        ]);

        let pkg = compile_with_llm(
            &transport,
            &mock_cfg(),
            "edge-search",
            &sample_prepass(),
            &[],
            "2026-11-30T12:35:00Z",
        )
        .expect("should succeed after 1 repair retry");

        assert_eq!(pkg.name, "Edge 关键词搜索");
        assert_eq!(pkg.inputs.len(), 1);
        assert_eq!(pkg.inputs[0].key, "query");
        // Exact original UIA locator & crop path preserved from Rust evidence!
        let loc = pkg.steps[0].locator.as_ref().expect("hydrated locator");
        assert_eq!(
            loc.uia.as_ref().unwrap().automation_id.as_deref(),
            Some("address-bar")
        );
        assert_eq!(
            loc.visual.crop_path.as_deref(),
            Some("assets/step-01-crop.png")
        );
        // LLM attempt to downgrade ConfirmBefore -> Safe MUST be rejected!
        assert!(matches!(
            pkg.steps[2].safety,
            SafetyLevel::ConfirmBefore { .. }
        ));
    }

    #[test]
    fn vlm_healer_projects_normalized_coords_and_patch_store_roundtrips() {
        let resp = json!({
            "choices": [{
                "message": {
                    "content": "{\"found\":true,\"x_norm\":0.5,\"y_norm\":0.25,\"confidence\":0.92,\"reason\":\"found moved button\"}"
                }
            }]
        })
        .to_string();
        let transport = MockTransport::new(vec![resp]);
        let step = SkillStep {
            id: "step-01".into(),
            intent: "点击导出按钮".into(),
            spoken_note: None,
            action: StepAction::Click {
                button: MouseButton::Left,
            },
            locator: None,
            safety: SafetyLevel::Safe,
        };
        let win = RectPx {
            x: 100,
            y: 200,
            width: 1000,
            height: 800,
        };
        let res = heal_with_vlm(&transport, &mock_cfg(), &step, b"fake-png", None, win)
            .expect("vlm heal should succeed");
        assert!(res.found);
        assert_eq!(res.screen_point, Some((600, 400)));
        assert!(res.confidence > 0.9);

        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("test-tmp-patch");
        let patch = LocatorPatch {
            step_id: "step-01".into(),
            healed_at_iso: "2026-11-30T12:36:00Z".into(),
            reason: res.reason,
            new_app: Some(AppMatch {
                process: "explorer.exe".into(),
                title_pattern: Some("Program Manager".into()),
                class_name: Some("Progman".into()),
            }),
            new_uia: None,
            new_rel_rect: RelRect {
                x: 0.48,
                y: 0.23,
                width: 0.04,
                height: 0.04,
            },
            new_crop_path: Some("patches/step-01-crop.png".into()),
            new_ocr_text: Some("导出".into()),
        };
        PatchStore::save(&dir, &patch).expect("save patch");
        let loaded = PatchStore::load(&dir, "step-01").expect("load patch");
        assert_eq!(loaded, patch);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compiler_normalizes_string_hotkey_keys_numeric_examples_and_shorthand_safety() {
        let quirky_ir = json!({
            "name": "快捷搜索",
            "description": "输入关键词并按回车",
            "inputs": [
                { "key": "limit", "label": "条数", "example": 10 }
            ],
            "steps": [
                {
                    "source_event_id": "ev_01",
                    "intent": "点击地址栏",
                    "action": { "type": "Click", "button": "Left" },
                    "safety": "safe"
                },
                {
                    "source_event_id": "ev_text_02",
                    "intent": "输入条数",
                    "action": { "type": "type_text", "text": "{{limit}}" }
                },
                {
                    "intent": "按回车提交",
                    "action": { "type": "hotkey", "keys": "Enter" }
                },
                {
                    "intent": "复制结果",
                    "action": { "type": "hotkey", "keys": "Ctrl+Shift+C" }
                }
            ]
        });
        let transport = MockTransport::new(vec![
            json!({ "choices": [{ "message": { "content": quirky_ir.to_string() } }] }).to_string(),
        ]);

        let pkg = compile_with_llm(
            &transport,
            &mock_cfg(),
            "quirky-test",
            &sample_prepass(),
            &[],
            "2026-12-02T05:59:00Z",
        )
        .expect("normalized IR should compile cleanly on first attempt");

        assert_eq!(pkg.inputs[0].example.as_deref(), Some("10"));
        assert_eq!(
            pkg.steps[2].action,
            StepAction::Hotkey {
                keys: vec!["Enter".into()],
                allow_desktop: false,
            }
        );
        assert_eq!(
            pkg.steps[3].action,
            StepAction::Hotkey {
                keys: vec!["Ctrl".into(), "Shift".into(), "C".into()],
                allow_desktop: false,
            }
        );
    }

    #[test]
    fn llm_workflow_node_supports_json_schema_and_vision_models() {
        use pts_core::LlmResponseFormat;

        use crate::node::run_llm_workflow_node;

        let transport = MockTransport::new(vec![
            json!({
                "choices": [{
                    "message": {
                        "content": "```json\n{\"category\":\"紧急工单\",\"priority\":\"P0\"}\n```"
                    }
                }]
            })
            .to_string(),
        ]);

        let out = run_llm_workflow_node(
            &transport,
            &mock_cfg(),
            "判断截图中工单类别",
            "请分类当前工单",
            LlmResponseFormat::JsonSchema,
            &["category".into(), "priority".into()],
            Some(&[0x89, 0x50, 0x4E, 0x47]),
        )
        .expect("vision json node should succeed");

        assert_eq!(out.model_used, "gpt-4o");
        let parsed = out.parsed_json.expect("parsed_json expected");
        assert_eq!(parsed["category"], "紧急工单");
        assert_eq!(parsed["priority"], "P0");
    }

    #[test]
    fn workflow_incremental_compile_preserves_manual_branches_and_groups() {
        use pts_core::{
            ConditionBranch, ConditionClause, NodeErrorPolicy, NodeKind, NodePosition,
            WorkflowEdge, WorkflowNode,
        };

        use crate::ir::compile_workflow_incremental;

        let fresh_resp = json!({
            "choices": [{
                "message": {
                    "content": json!({
                        "name": "Edge 搜索",
                        "description": "打开 Edge 搜索关键词",
                        "inputs": [
                            { "key": "query", "label": "关键词", "type": "string", "example": "go语言教程" }
                        ],
                        "steps": [
                            { "source_event_id": "ev_01", "intent": "点击地址栏", "action": null, "safety": { "level": "safe" } },
                            { "source_event_id": "ev_text_02", "intent": "输入 {{query}}", "action": { "type": "type_text", "text": "{{query}}" }, "safety": { "level": "safe" } },
                            { "source_event_id": "ev_03", "intent": "点击发送", "action": null, "safety": { "level": "confirm_before", "reason": "确认发送" } }
                        ],
                        "groups": [
                            { "title": "打开与输入", "color": "indigo", "step_ids": ["ev_01", "ev_text_02"] }
                        ]
                    }).to_string()
                }
            }]
        })
        .to_string();

        let t1 = MockTransport::new(vec![fresh_resp]);
        let mut pkg = compile_workflow_incremental(
            &t1,
            &mock_cfg(),
            "edge-inc",
            None,
            Some(&sample_prepass()),
            &[],
            "2026-12-07T00:00:00Z",
        )
        .expect("fresh incremental compile should succeed");
        let wf = pkg.workflow.as_mut().unwrap();
        assert_eq!(wf.groups.len(), 1);
        assert_eq!(wf.groups[0].title, "打开与输入");
        assert!(wf.nodes.iter().all(|n| n.compiled));

        wf.nodes.push(WorkflowNode {
            id: "cond_1".into(),
            label: "手工条件".into(),
            position: NodePosition::default(),
            group_id: None,
            parent_loop_id: None,
            compiled: true,
            error_policy: NodeErrorPolicy::default(),
            kind: NodeKind::Condition {
                branches: vec![ConditionBranch {
                    id: "case_0".into(),
                    label: "分支".into(),
                    logic: Default::default(),
                    clauses: vec![ConditionClause::VarCompare {
                        left_expr: "{{query}}".into(),
                        op: Default::default(),
                        right_expr: "go".into(),
                    }],
                }],
            },
        });
        wf.nodes.push(WorkflowNode {
            id: "branch_type_new".into(),
            label: "在 notepad.exe 中输入「hello」".into(),
            position: NodePosition::default(),
            group_id: None,
            parent_loop_id: None,
            compiled: false,
            error_policy: NodeErrorPolicy::default(),
            kind: NodeKind::UiAction {
                step: SkillStep {
                    id: "branch_type_new".into(),
                    intent: "在 notepad.exe 中输入「hello」".into(),
                    spoken_note: None,
                    action: StepAction::TypeText {
                        text: "hello".into(),
                    },
                    locator: None,
                    safety: SafetyLevel::Safe,
                },
            },
        });
        wf.edges.push(WorkflowEdge {
            id: "e-man-1".into(),
            source: "cond_1".into(),
            source_handle: "case_0".into(),
            target: "branch_type_new".into(),
            target_handle: "in".into(),
        });

        let inc_resp = json!({
            "choices": [{
                "message": {
                    "content": json!({
                        "name": "增量补全",
                        "description": "忽略",
                        "inputs": [
                            { "key": "greeting", "label": "问候语", "type": "string", "example": "hello" }
                        ],
                        "steps": [
                            {
                                "source_event_id": "branch_type_new",
                                "intent": "在记事本输入 {{greeting}}",
                                "action": { "type": "type_text", "text": "{{greeting}}" },
                                "safety": { "level": "confirm_before", "reason": "确认发送" }
                            }
                        ]
                    }).to_string()
                }
            }]
        })
        .to_string();

        let t2 = MockTransport::new(vec![inc_resp]);
        let updated = compile_workflow_incremental(
            &t2,
            &mock_cfg(),
            "edge-inc",
            Some(&pkg),
            None,
            &[],
            "2026-12-07T00:00:00Z",
        )
        .expect("incremental compile on manual DAG should succeed");

        let uwf = updated.workflow.as_ref().unwrap();
        assert!(uwf.nodes.iter().any(|n| n.id == "cond_1"));
        assert_eq!(uwf.groups.len(), 1);
        assert!(uwf.edges.iter().any(|e| e.id == "e-man-1"));
        let br = uwf.nodes.iter().find(|n| n.id == "branch_type_new").unwrap();
        assert!(br.compiled);
        assert_eq!(br.label, "在记事本输入 {{greeting}}");
        assert!(updated.inputs.iter().any(|i| i.key == "query"));
        assert!(updated.inputs.iter().any(|i| i.key == "greeting"));
    }
}
