pub mod bundle;
pub mod capture;
pub mod error;
pub mod markdown;
pub mod matcher;
pub mod prepass;
pub mod skill;
pub mod workflow;

pub use bundle::{
    ArchiveEntry, RedactOptions, RedactedSkill, crc32_ieee, read_zip_store,
    redact_sensitive_string, redact_skill_for_share, sanitize_archive_path, write_zip_store,
};

pub use capture::{
    ProbeSession, RawClickEvent, RawEvent, RawKeyEvent, RawTextCommit, SpeechSegment,
    is_high_risk_label,
};
pub use error::PtsError;
pub use markdown::render_skill_markdown;
pub use matcher::{
    GrayImage, MIN_TEMPLATE_STDDEV, TemplateMatch, UiaCandidate, find_template, score_uia_candidate,
};
pub use prepass::{
    CleanedStep, PrepassConfig, PrepassResult, attach_speech_to_skill,
    render_interleaved_timeline, run_prepass,
};
pub use skill::{
    AppMatch, LocatorBundle, MouseButton, PrivacyPolicy, RectPx, RelRect, SCHEMA_VERSION,
    SafetyLevel, SkillInput, SkillPackage, SkillStep, StepAction, UiaLocator, VisualLocator,
    WORKFLOW_SCHEMA_VERSION, substitute_vars, utc_iso_now,
};
pub use workflow::{
    CompareOp, ConditionBranch, ConditionClause, ConditionLogic, ExtractSource, HumanGateMode,
    LlmResponseFormat, LoopMode, NodeErrorPolicy, NodeKind, NodePosition, StageGroup,
    TransformMode, UiCheckKind, WorkflowEdge, WorkflowGraph, WorkflowNode, WorkflowOutput,
    WorkflowVarDef, WorkflowVarType, kahn_sort_scope, lookup_var_path, resolve_template_expr,
    steps_to_workflow_graph, validate_workflow_dag, value_to_display_string,
    workflow_to_linear_steps,
};

#[cfg(test)]
mod tests {
    use crate::capture::{
        ProbeSession, RawClickEvent, RawEvent, RawKeyEvent, RawTextCommit, SpeechSegment,
        is_high_risk_label,
    };
    use crate::markdown::render_skill_markdown;
    use crate::matcher::{GrayImage, UiaCandidate, find_template, score_uia_candidate};
    use crate::prepass::{PrepassConfig, render_interleaved_timeline, run_prepass};
    use crate::skill::{
        AppMatch, LocatorBundle, MouseButton, RectPx, RelRect, SCHEMA_VERSION, SafetyLevel,
        SkillInput, SkillPackage, StepAction, UiaLocator, VisualLocator,
    };

    #[test]
    fn rect_normalization_and_oversized_blackbox_detection() {
        let win = RectPx {
            x: 100,
            y: 50,
            width: 1000,
            height: 800,
        };
        let btn = RectPx {
            x: 300,
            y: 250,
            width: 100,
            height: 40,
        };
        let rel = btn.normalize_in(&win);
        assert!((rel.x - 0.20).abs() < 1e-6);
        assert!((rel.y - 0.25).abs() < 1e-6);
        let projected = rel.to_rect_in(&win);
        assert_eq!(projected, btn);
        assert!(!btn.is_oversized_in(&win, 0.40));

        let blackbox = RectPx {
            x: 110,
            y: 60,
            width: 800,
            height: 600,
        };
        assert!(blackbox.is_oversized_in(&win, 0.40));
    }

    #[test]
    fn uia_candidate_scoring_prefers_exact_id_and_name() {
        let win = RectPx {
            x: 0,
            y: 0,
            width: 1200,
            height: 900,
        };
        let target = UiaLocator {
            control_type: "Button".into(),
            name: Some("Export".into()),
            automation_id: Some("btnExport".into()),
            class_name: None,
            aria_role: Some("button".into()),
            ancestors: vec!["Toolbar".into(), "Ribbon".into()],
            is_blackbox_pane: false,
        };
        let expected_rel = RelRect {
            x: 0.5,
            y: 0.1,
            width: 0.08,
            height: 0.04,
        };
        let exact = UiaCandidate {
            locator: target.clone(),
            rect: expected_rel.to_rect_in(&win),
        };
        let wrong = UiaCandidate {
            locator: UiaLocator {
                control_type: "Button".into(),
                name: Some("Cancel".into()),
                automation_id: Some("btnCancel".into()),
                class_name: None,
                aria_role: Some("button".into()),
                ancestors: vec!["Dialog".into()],
                is_blackbox_pane: false,
            },
            rect: RectPx {
                x: 20,
                y: 800,
                width: 80,
                height: 30,
            },
        };

        let exact_score = score_uia_candidate(&target, &expected_rel, &win, &exact);
        let wrong_score = score_uia_candidate(&target, &expected_rel, &win, &wrong);
        assert!(exact_score > wrong_score + 80);
    }

    #[test]
    fn template_matcher_finds_shifted_patch_and_rejects_noise() {
        let w = 64u32;
        let h = 48u32;
        let mut haystack = GrayImage {
            width: w,
            height: h,
            pixels: vec![30; (w * h) as usize],
        };
        // Paint a distinct 12x10 feature pattern at (28, 19)
        for py in 0..10u32 {
            for px in 0..12u32 {
                let val = if (px + py) % 2 == 0 { 220 } else { 80 };
                haystack.pixels[((19 + py) * w + (28 + px)) as usize] = val;
            }
        }
        let needle = haystack.crop(28, 19, 12, 10).expect("valid crop");
        let matched = find_template(&haystack, &needle, Some((24, 22)), Some(16))
            .expect("should find shifted pattern");
        assert_eq!((matched.x, matched.y), (28, 19));
        assert!(matched.score > 0.99);

        let unrelated = GrayImage {
            width: 12,
            height: 10,
            pixels: (0..120).map(|i| (i * 19 % 255) as u8).collect(),
        };
        let mismatched = find_template(&haystack, &unrelated, None, None).unwrap();
        assert!(mismatched.score < 0.65);
    }

    #[test]
    fn template_matcher_rejects_flat_uniform_patch() {
        let haystack = GrayImage {
            width: 320,
            height: 240,
            pixels: vec![24; 320 * 240],
        };
        let flat_needle = GrayImage {
            width: 96,
            height: 56,
            pixels: vec![24; 96 * 56],
        };
        assert!(find_template(&haystack, &flat_needle, None, None).is_none());
    }

    #[test]
    fn template_matcher_pyramid_finds_exact_target_in_large_frame() {
        let w = 640u32;
        let h = 480u32;
        let mut haystack = GrayImage {
            width: w,
            height: h,
            pixels: vec![28; (w * h) as usize],
        };
        let tx = 413u32;
        let ty = 287u32;
        let nw = 64u32;
        let nh = 48u32;
        for py in 0..nh {
            for px in 0..nw {
                let border = px < 3 || py < 3 || px + 3 >= nw || py + 3 >= nh;
                let glyph = (px / 6 + py / 6) % 2 == 0;
                let val = if border {
                    235
                } else if glyph {
                    185
                } else {
                    65
                };
                haystack.pixels[((ty + py) * w + (tx + px)) as usize] = val;
            }
        }
        let needle = haystack.crop(tx, ty, nw, nh).expect("crop needle");
        let matched = find_template(&haystack, &needle, None, None)
            .expect("pyramid search should locate textured target");
        assert_eq!((matched.x, matched.y), (tx, ty));
        assert!(matched.score > 0.99);
    }

    #[test]
    fn skill_package_json_roundtrip_and_markdown_rendering() {
        let session = ProbeSession {
            created_at_iso: "2026-11-30T11:20:00+08:00".into(),
            dpi_aware: true,
            events: vec![RawClickEvent {
                id: "ev_01".into(),
                t_ms: 1200,
                x: 400,
                y: 300,
                button: MouseButton::Left,
                window_rect: RectPx {
                    x: 0,
                    y: 0,
                    width: 1000,
                    height: 800,
                },
                element_rect: Some(RectPx {
                    x: 360,
                    y: 280,
                    width: 80,
                    height: 40,
                }),
                locator: LocatorBundle {
                    app: AppMatch {
                        process: "EXCEL.EXE".into(),
                        title_pattern: Some("汇总.xlsx".into()),
                        class_name: None,
                    },
                    uia: Some(UiaLocator {
                        control_type: "Button".into(),
                        name: Some("发送报表".into()),
                        automation_id: Some("SendBtn".into()),
                        class_name: None,
                        aria_role: None,
                        ancestors: vec!["Ribbon".into()],
                        is_blackbox_pane: false,
                    }),
                    visual: VisualLocator {
                        ocr_text: None,
                        crop_path: Some("assets/step-01-crop.png".into()),
                        context_path: Some("assets/step-01-context.png".into()),
                        rel_rect: RelRect {
                            x: 0.36,
                            y: 0.35,
                            width: 0.08,
                            height: 0.05,
                        },
                    },
                },
                capture_latency_ms: 14,
                blackbox_detected: false,
                post_change_ratio: Some(0.12),
            }],
            raw_stream: Vec::new(),
            speech: Vec::new(),
        };

        assert!(is_high_risk_label("发送报表"));
        let mut pkg = session.to_draft_skill("demo-send", "发送月报");
        pkg.inputs.push(SkillInput {
            key: "report_dir".into(),
            label: "报表目录".into(),
            input_type: "folder".into(),
            example: Some("D:\\Reports".into()),
            default_value: None,
        });

        let json = serde_json::to_string_pretty(&pkg).unwrap();
        let parsed: SkillPackage = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.schema_version, SCHEMA_VERSION);
        assert!(matches!(
            parsed.steps[0].safety,
            SafetyLevel::ConfirmBefore { .. }
        ));

        let md = render_skill_markdown(&parsed);
        assert!(md.contains("# 发送月报"));
        assert!(md.contains("report_dir"));
        assert!(md.contains("红灯确认"));
        assert!(md.contains("assets/step-01-context.png"));
    }

    fn sample_click(id: &str, t_ms: u64, x: i32, y: i32, blackbox: bool, diff: Option<f32>) -> RawClickEvent {
        RawClickEvent {
            id: id.into(),
            t_ms,
            x,
            y,
            button: MouseButton::Left,
            window_rect: RectPx {
                x: 0,
                y: 0,
                width: 1000,
                height: 800,
            },
            element_rect: None,
            locator: LocatorBundle {
                app: AppMatch {
                    process: "EXCEL.EXE".into(),
                    title_pattern: Some("汇总.xlsx".into()),
                    class_name: None,
                },
                uia: Some(UiaLocator {
                    control_type: if blackbox { "Pane" } else { "DataItem" }.into(),
                    name: if blackbox { None } else { Some("B2".into()) },
                    automation_id: None,
                    class_name: None,
                    aria_role: None,
                    ancestors: Vec::new(),
                    is_blackbox_pane: blackbox,
                }),
                visual: VisualLocator {
                    ocr_text: None,
                    crop_path: None,
                    context_path: None,
                    rel_rect: RelRect {
                        x: 0.2,
                        y: 0.2,
                        width: 0.05,
                        height: 0.05,
                    },
                },
            },
            capture_latency_ms: 10,
            blackbox_detected: blackbox,
            post_change_ratio: diff,
        }
    }

    #[test]
    fn prepass_merges_double_clicks_drops_blank_noops_and_merges_typing_with_backspace() {
        let events = vec![
            // Stray blank click with 0.0 visual diff -> dropped
            RawEvent::Click(sample_click("ev_01", 100, 50, 50, true, Some(0.0))),
            // Double click at (200, 200) -> merged
            RawEvent::Click(sample_click("ev_02", 1000, 200, 200, false, Some(0.05))),
            RawEvent::Click(sample_click("ev_03", 1220, 202, 201, false, Some(0.10))),
            // Blank click immediately followed by typing -> preserved!
            RawEvent::Click(sample_click("ev_04", 2000, 300, 300, true, Some(0.001))),
            RawEvent::Key(RawKeyEvent {
                t_ms: 2300,
                vk: 0x36,
                text: Some("6".into()),
                modifiers: vec![],
                is_password_field: false,
                app_process: "EXCEL.EXE".into(),
                window_title: Some("汇总.xlsx".into()),
            }),
            RawEvent::Key(RawKeyEvent {
                t_ms: 2400,
                vk: 0x39,
                text: Some("9".into()),
                modifiers: vec![],
                is_password_field: false,
                app_process: "EXCEL.EXE".into(),
                window_title: Some("汇总.xlsx".into()),
            }),
            RawEvent::Key(RawKeyEvent {
                t_ms: 2500,
                vk: 0x08,
                text: Some("Backspace".into()),
                modifiers: vec![],
                is_password_field: false,
                app_process: "EXCEL.EXE".into(),
                window_title: Some("汇总.xlsx".into()),
            }),
            RawEvent::Key(RawKeyEvent {
                t_ms: 2600,
                vk: 0x32,
                text: Some("2".into()),
                modifiers: vec![],
                is_password_field: false,
                app_process: "EXCEL.EXE".into(),
                window_title: Some("汇总.xlsx".into()),
            }),
            RawEvent::Key(RawKeyEvent {
                t_ms: 2700,
                vk: 0x0D,
                text: Some("Enter".into()),
                modifiers: vec![],
                is_password_field: false,
                app_process: "EXCEL.EXE".into(),
                window_title: Some("汇总.xlsx".into()),
            }),
            // Password typing -> redacted
            RawEvent::Key(RawKeyEvent {
                t_ms: 5000,
                vk: 0x41,
                text: Some("s".into()),
                modifiers: vec![],
                is_password_field: true,
                app_process: "chrome.exe".into(),
                window_title: Some("Login".into()),
            }),
            RawEvent::Key(RawKeyEvent {
                t_ms: 5100,
                vk: 0x42,
                text: Some("e".into()),
                modifiers: vec![],
                is_password_field: true,
                app_process: "chrome.exe".into(),
                window_title: Some("Login".into()),
            }),
        ];

        let res = run_prepass(&events, &PrepassConfig::default());
        assert_eq!(res.dropped_noop_clicks, 1);
        assert_eq!(res.merged_double_clicks, 1);
        assert_eq!(res.redacted_passwords, 1);
        assert_eq!(res.steps.len(), 5);
        assert!(matches!(res.steps[0].action, StepAction::DoubleClick { .. }));
        assert!(matches!(res.steps[1].action, StepAction::Click { .. }));
        assert_eq!(res.steps[2].action, StepAction::TypeText { text: "62".into() });
        assert_eq!(
            res.steps[3].action,
            StepAction::Hotkey {
                keys: vec!["Enter".into()],
                allow_desktop: false,
            }
        );
        assert_eq!(
            res.steps[4].action,
            StepAction::TypeText {
                text: "<REDACTED_PASSWORD>".into()
            }
        );

        let timeline = render_interleaved_timeline(
            &res.steps,
            &[SpeechSegment {
                start_ms: 1500,
                end_ms: 2800,
                text: "把金额填进 B2 单元格".into(),
            }],
        );
        assert!(timeline.contains("SPEECH \"把金额填进 B2 单元格\""));
        assert!(timeline.contains("DBLCLK app=EXCEL.EXE"));
        assert!(timeline.contains("TYPE   app=EXCEL.EXE text=\"62\""));
    }

    #[test]
    fn prepass_replaces_chinese_ime_pinyin_keys_with_uia_committed_text() {
        let events = vec![
            RawEvent::Click(sample_click("ev_01", 1000, 400, 100, false, Some(0.05))),
            RawEvent::Key(RawKeyEvent {
                t_ms: 1200,
                vk: 0x47,
                text: Some("g".into()),
                modifiers: vec![],
                is_password_field: false,
                app_process: "msedge.exe".into(),
                window_title: Some("New Tab".into()),
            }),
            RawEvent::Key(RawKeyEvent {
                t_ms: 1300,
                vk: 0x4F,
                text: Some("o".into()),
                modifiers: vec![],
                is_password_field: false,
                app_process: "msedge.exe".into(),
                window_title: Some("New Tab".into()),
            }),
            RawEvent::Key(RawKeyEvent {
                t_ms: 1500,
                vk: 0x0D,
                text: Some("Enter".into()),
                modifiers: vec![],
                is_password_field: false,
                app_process: "msedge.exe".into(),
                window_title: Some("New Tab".into()),
            }),
            RawEvent::Key(RawKeyEvent {
                t_ms: 1800,
                vk: 0x59,
                text: Some("y".into()),
                modifiers: vec![],
                is_password_field: false,
                app_process: "msedge.exe".into(),
                window_title: Some("New Tab".into()),
            }),
            RawEvent::TextCommit(RawTextCommit {
                t_ms: 2100,
                text: "go语言教程 初级".into(),
                is_password_field: false,
                app_process: "msedge.exe".into(),
                window_title: Some("New Tab".into()),
            }),
            RawEvent::Key(RawKeyEvent {
                t_ms: 2110,
                vk: 0x0D,
                text: Some("Enter".into()),
                modifiers: vec![],
                is_password_field: false,
                app_process: "msedge.exe".into(),
                window_title: Some("New Tab".into()),
            }),
        ];

        let res = run_prepass(&events, &PrepassConfig::default());
        assert_eq!(res.steps.len(), 3);
        assert!(matches!(res.steps[0].action, StepAction::Click { .. }));
        assert_eq!(
            res.steps[1].action,
            StepAction::TypeText {
                text: "go语言教程 初级".into()
            }
        );
        assert_eq!(
            res.steps[2].action,
            StepAction::Hotkey {
                keys: vec!["Enter".into()],
                allow_desktop: false,
            }
        );
    }

    #[test]
    fn frame_diff_ratio_measures_changed_area() {
        let a = GrayImage {
            width: 20,
            height: 20,
            pixels: vec![50; 400],
        };
        let mut b = a.clone();
        assert_eq!(a.frame_diff_ratio(&b, 12), 0.0);
        for p in &mut b.pixels[0..100] {
            *p = 200;
        }
        let ratio = a.frame_diff_ratio(&b, 12);
        assert!((ratio - 0.25).abs() < 1e-4);
    }

    #[test]
    fn zip_store_roundtrip_enforces_whitelist_and_crc() {
        use crate::bundle::{ArchiveEntry, read_zip_store, sanitize_archive_path, write_zip_store};

        assert!(sanitize_archive_path("../evil.json").is_err());
        assert!(sanitize_archive_path("session.json").is_err());
        assert!(sanitize_archive_path("patches/step-01.json").is_err());
        assert!(sanitize_archive_path("assets/audio/seg-01.wav").is_err());
        assert_eq!(sanitize_archive_path("assets\\step-01-crop.png").unwrap(), "assets/step-01-crop.png");

        let entries = vec![
            ArchiveEntry {
                path: "skill.json".into(),
                bytes: b"{\"id\":\"demo\"}".to_vec(),
            },
            ArchiveEntry {
                path: "SKILL.md".into(),
                bytes: b"# Demo\n".to_vec(),
            },
            ArchiveEntry {
                path: "assets/step-01-crop.png".into(),
                bytes: vec![0x89, b'P', b'N', b'G', 1, 2, 3, 4],
            },
        ];
        let zip = write_zip_store(&entries).expect("write zip");
        let parsed = read_zip_store(&zip).expect("read zip");
        assert_eq!(parsed, entries);

        // Corrupt a payload byte -> CRC-32 check must reject.
        let mut bad = zip.clone();
        bad[42] ^= 0xFF;
        assert!(read_zip_store(&bad).is_err());
    }

    #[test]
    fn privacy_redactor_scrubs_paths_keys_emails_phones_and_explicit_rules() {
        use crate::bundle::{RedactOptions, redact_sensitive_string, redact_skill_for_share};
        use crate::skill::{PrivacyPolicy, SkillStep};

        let raw = r#"打开 C:\Users\DemoUser\Desktop\a.xlsx，联系 alice@example.com 或 13812345678，密钥 sk-0a2f3fb8f9bf4816b09832c9fbbfa4f0"#;
        let (clean, count) = redact_sensitive_string(raw);
        assert_eq!(count, 4);
        assert!(clean.contains(r"C:\Users\<USER>\Desktop\a.xlsx"));
        assert!(clean.contains("<REDACTED_EMAIL>"));
        assert!(clean.contains("<REDACTED_PHONE>"));
        assert!(clean.contains("<REDACTED_KEY>"));
        assert!(!clean.contains("DemoUser"));
        assert!(!clean.contains("13812345678"));
        assert!(!clean.contains("sk-0a2f3f"));

        let pkg = SkillPackage {
            schema_version: SCHEMA_VERSION,
            id: "share-demo".into(),
            name: "分享测试".into(),
            description: r"目录 C:\Users\Alice\docs".into(),
            inputs: vec![SkillInput {
                key: "email".into(),
                label: "收件人".into(),
                input_type: "string".into(),
                example: Some("bob@corp.cn".into()),
                default_value: None,
            }],
            outputs: Vec::new(),
            steps: vec![SkillStep {
                id: "step-01".into(),
                intent: "输入内部密码".into(),
                spoken_note: Some("发给 13900001111".into()),
                action: StepAction::TypeText {
                    text: "my-secret-pass".into(),
                },
                locator: None,
                safety: SafetyLevel::Safe,
            }],
            workflow: None,
            privacy: PrivacyPolicy {
                redact_on_share: vec!["step-01.typed_value".into()],
            },
        };

        let redacted = redact_skill_for_share(&pkg, RedactOptions::default());
        assert!(redacted.redacted_count >= 4);
        assert_eq!(
            redacted.package.steps[0].action,
            StepAction::TypeText {
                text: "<REDACTED>".into()
            }
        );
        assert!(!redacted.markdown.contains("my-secret-pass"));
        assert!(!redacted.markdown.contains("Alice"));
        assert!(!redacted.markdown.contains("bob@corp.cn"));
        assert!(!redacted.markdown.contains("13900001111"));
    }

    #[test]
    fn substitute_vars_replaces_declared_and_unwraps_accidental_natural_braces() {
        use std::collections::HashMap;

        use crate::skill::substitute_vars;

        let mut vars = HashMap::new();
        vars.insert("keyword".into(), "Rust MCP".into());
        vars.insert("count".into(), "10".into());

        assert_eq!(
            substitute_vars("搜索 {{keyword}} 前 {{count}} 条", &vars),
            "搜索 Rust MCP 前 10 条"
        );
        assert_eq!(
            substitute_vars("{{把这份周报发给产品群}}", &vars),
            "把这份周报发给产品群"
        );
        assert_eq!(substitute_vars("{{unbound_key}}", &vars), "{{unbound_key}}");
    }

    #[test]
    fn workflow_v1_migrates_to_v2_dag_and_validates_cycles() {
        use std::collections::HashMap;

        use crate::skill::{PrivacyPolicy, SkillStep, WORKFLOW_SCHEMA_VERSION};
        use crate::workflow::{
            NodeKind, WorkflowEdge, resolve_template_expr, validate_workflow_dag,
            workflow_to_linear_steps,
        };

        let mut pkg = SkillPackage {
            schema_version: SCHEMA_VERSION,
            id: "legacy-skill".into(),
            name: "旧版线性技能".into(),
            description: "测试向后兼容升级".into(),
            inputs: vec![SkillInput {
                key: "query".into(),
                label: "关键词".into(),
                input_type: "string".into(),
                example: Some("PTS".into()),
                default_value: None,
            }],
            outputs: Vec::new(),
            steps: vec![
                SkillStep {
                    id: "step-01".into(),
                    intent: "点击搜索框".into(),
                    spoken_note: None,
                    action: StepAction::Click {
                        button: MouseButton::Left,
                    },
                    locator: None,
                    safety: SafetyLevel::Safe,
                },
                SkillStep {
                    id: "step-02".into(),
                    intent: "输入关键词".into(),
                    spoken_note: None,
                    action: StepAction::TypeText {
                        text: "{{query}}".into(),
                    },
                    locator: None,
                    safety: SafetyLevel::Safe,
                },
            ],
            workflow: None,
            privacy: PrivacyPolicy::default(),
        };

        let wf = pkg.ensure_workflow().clone();
        assert_eq!(pkg.schema_version, WORKFLOW_SCHEMA_VERSION);
        assert_eq!(wf.nodes.len(), 4); // start, step-01, step-02, end
        assert_eq!(wf.edges.len(), 3);
        let order = validate_workflow_dag(&wf).expect("migrated workflow must be valid DAG");
        assert_eq!(order, vec!["start", "step-01", "step-02", "end"]);

        let linear = workflow_to_linear_steps(&wf);
        assert_eq!(linear.len(), 2);
        assert_eq!(linear[0].id, "step-01");
        assert!(matches!(wf.nodes[0].kind, NodeKind::Start { .. }));

        // Injecting a cycle must fail validation.
        let mut cyclic = wf.clone();
        cyclic.edges.push(WorkflowEdge {
            id: "bad-back-edge".into(),
            source: "step-02".into(),
            source_handle: "out".into(),
            target: "step-01".into(),
            target_handle: "in".into(),
        });
        assert!(validate_workflow_dag(&cyclic).is_err());

        // Dotted variable lookup in templates.
        let mut ctx = HashMap::new();
        ctx.insert(
            "extract_1".into(),
            serde_json::json!({ "text": "已完成 12 条" }),
        );
        ctx.insert("query".into(), serde_json::json!("日报"));
        assert_eq!(
            resolve_template_expr("{{query}}: {{extract_1.text}}", &ctx),
            "日报: 已完成 12 条"
        );
    }
}
