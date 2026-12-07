pub mod dialog;
pub mod dpi;
pub mod elevation;
pub mod frame;
pub mod hooks;
pub mod hotkey;
pub mod ocr;
pub mod package;
pub mod replay;
pub mod uia;
pub mod window;

pub use dialog::{
    pick_folder_dialog, pick_open_skill_dialog, pick_save_skill_dialog, relaunch_as_admin,
    relaunch_as_admin_with_extra_args,
};
pub use dpi::enable_per_monitor_v2_dpi;
pub use elevation::{
    ELEVATED_TASK_NAME, build_elevated_task_xml, current_user_sid_string,
    register_elevated_scheduled_task, remove_elevated_scheduled_task,
    run_elevated_scheduled_task_and_wait_ack, set_normal_process_priority,
    write_elevated_launch_ack,
};
pub use frame::{FrameRingBuffer, RgbaFrame, capture_rect, capture_virtual_screen};
pub use hooks::{HookInputEvent, InputHookGuard};
pub use hotkey::{GlobalHotkeyManager, HotkeyBindResult, ParsedHotkey, parse_hotkey};
pub use ocr::{
    OcrTextBox, extract_dominant_ocr_text, find_ocr_target, normalize_ocr_text, recognize_frame_ocr,
};
pub use package::{ExportReport, ImportReport, export_skill_bundle, import_skill_bundle};
pub use replay::{
    LocateOutcome, LocateTier, check_ui_condition, effective_step_app, execute_click,
    execute_double_click, execute_hotkey, execute_type_text, is_terminal_process, locate_step,
    locate_step_with_wait, paste_text_via_clipboard_ctrl_v, read_clipboard_text,
    read_ocr_locator_text, read_uia_locator_text, should_wait_for_launched_app, step_triggers_uac,
    summon_windows_search, terminal_paste_chord, wait_for_app_window_after_desktop_launch,
    wait_for_launched_app_window,
};
pub use uia::{
    UiaFindResult, UiaInspectResult, UiaWorker, control_type_name, diagnose_uia_at,
    process_is_elevated,
};
pub use window::{
    DesktopShellWindows, WindowInfo, find_desktop_shell_windows, find_window_by_app, focus_window,
    foreground_window, is_desktop_app, is_desktop_class_or_title, is_desktop_window,
    is_window_cloaked, is_windows_search_app, is_windows_search_process,
    open_windows_search_window, reveal_desktop_if_needed, snapshot_visible_hwnds, window_at_point,
};

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use pts_core::RectPx;

    use crate::frame::RgbaFrame;
    use crate::uia::control_type_name;

    #[test]
    fn frame_crop_draw_red_box_and_png_roundtrip() {
        let mut frame = RgbaFrame {
            origin_x: 100,
            origin_y: 200,
            width: 32,
            height: 24,
            rgba: vec![40; 32 * 24 * 4],
        };
        for chunk in frame.rgba.chunks_exact_mut(4) {
            chunk[3] = 255;
        }
        frame.draw_red_box(
            RectPx {
                x: 104,
                y: 204,
                width: 10,
                height: 8,
            },
            2,
        );
        // Pixel (104, 204) is local (4, 4) -> red.
        let idx = (4 * 32 + 4) * 4;
        assert_eq!(&frame.rgba[idx..idx + 4], &[239, 68, 68, 255]);

        let cropped = frame
            .crop_screen_rect(RectPx {
                x: 104,
                y: 204,
                width: 10,
                height: 8,
            })
            .expect("crop should succeed");
        assert_eq!((cropped.width, cropped.height), (10, 8));

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("test-tmp");
        let path = dir.join(format!("pts-win-test-{stamp}.png"));
        cropped.save_png(&path).expect("save png");
        let loaded = RgbaFrame::load_png(&path).expect("load png");
        assert_eq!((loaded.width, loaded.height), (10, 8));
        assert_eq!(loaded.rgba, cropped.rgba);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn control_type_mapping_covers_common_controls() {
        assert_eq!(control_type_name(50000), "Button");
        assert_eq!(control_type_name(50004), "Edit");
        assert_eq!(control_type_name(50033), "Pane");
    }

    #[test]
    fn ocr_normalization_and_proximity_matching_handle_chinese_spaces() {
        use crate::ocr::{OcrTextBox, find_ocr_target, normalize_ocr_text};

        assert_eq!(normalize_ocr_text(" 发 送  消 息 "), "发送消息");
        assert_eq!(normalize_ocr_text("New   Tab"), "new tab");

        let win = RectPx {
            x: 0,
            y: 0,
            width: 1200,
            height: 800,
        };
        let boxes = vec![
            OcrTextBox {
                text: "发 送".into(),
                rect: RectPx {
                    x: 100,
                    y: 100,
                    width: 60,
                    height: 28,
                },
                is_line: true,
            },
            OcrTextBox {
                text: "发 送".into(),
                rect: RectPx {
                    x: 920,
                    y: 710,
                    width: 60,
                    height: 28,
                },
                is_line: true,
            },
        ];

        let (rect, score, matched) =
            find_ocr_target(&boxes, "发送", (950, 720), win).expect("should find OCR target");
        assert_eq!(matched, "发送");
        assert!(score >= 0.94);
        assert_eq!(rect.x, 920);
    }

    #[test]
    fn focus_privacy_blur_and_skill_bundle_export_import_roundtrip() {
        use pts_core::{
            AppMatch, LocatorBundle, MouseButton, PrivacyPolicy, RedactOptions, RelRect,
            SCHEMA_VERSION, SafetyLevel, SkillPackage, SkillStep, StepAction, VisualLocator,
        };

        use crate::package::{export_skill_bundle, import_skill_bundle};

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join(format!("test-tmp-bundle-{stamp}"));
        let src_dir = root.join("src-skill");
        let dst_root = root.join("imported-root");
        let out_file = root.join("shared.skill");
        std::fs::create_dir_all(src_dir.join("assets")).unwrap();
        std::fs::create_dir_all(src_dir.join("patches")).unwrap();

        // Build a synthetic 200x120 screenshot with alternating black/white stripes.
        let mut ctx = RgbaFrame {
            origin_x: 0,
            origin_y: 0,
            width: 200,
            height: 120,
            rgba: vec![0; 200 * 120 * 4],
        };
        for y in 0..120u32 {
            for x in 0..200u32 {
                let idx = ((y * 200 + x) * 4) as usize;
                let v = if (x + y) % 2 == 0 { 240 } else { 20 };
                ctx.rgba[idx] = v;
                ctx.rgba[idx + 1] = v;
                ctx.rgba[idx + 2] = v;
                ctx.rgba[idx + 3] = 255;
            }
        }
        ctx.save_png(&src_dir.join("assets/step-01-context.png")).unwrap();
        ctx.crop_screen_rect(RectPx {
            x: 150,
            y: 80,
            width: 30,
            height: 20,
        })
        .unwrap()
        .save_png(&src_dir.join("assets/step-01-crop.png"))
        .unwrap();
        // Private files that MUST NOT be exported.
        std::fs::write(src_dir.join("session.json"), r#"{"secret":"raw"}"#).unwrap();
        std::fs::write(src_dir.join("patches/step-01.json"), r#"{"local":true}"#).unwrap();

        let pkg = SkillPackage {
            schema_version: SCHEMA_VERSION,
            id: "demo-share".into(),
            name: "分享技能".into(),
            description: r"位于 C:\Users\DemoUser\Work 的测试".into(),
            inputs: vec![],
            outputs: vec![],
            steps: vec![
                SkillStep {
                    id: "step-01".into(),
                    intent: "点击右下角发送".into(),
                    spoken_note: None,
                    action: StepAction::Click {
                        button: MouseButton::Left,
                    },
                    locator: Some(LocatorBundle {
                        app: AppMatch {
                            process: "demo.exe".into(),
                            title_pattern: Some("联系 alice@test.com".into()),
                            class_name: None,
                        },
                        uia: None,
                        visual: VisualLocator {
                            ocr_text: Some("发送".into()),
                            crop_path: Some("assets/step-01-crop.png".into()),
                            context_path: Some("assets/step-01-context.png".into()),
                            rel_rect: RelRect {
                                x: 0.75,
                                y: 0.70,
                                width: 0.15,
                                height: 0.15,
                            },
                        },
                    }),
                    safety: SafetyLevel::Safe,
                },
                SkillStep {
                    id: "step-02".into(),
                    intent: "输入密钥".into(),
                    spoken_note: None,
                    action: StepAction::TypeText {
                        text: "sk-1234567890abcdef123456".into(),
                    },
                    locator: None,
                    safety: SafetyLevel::Safe,
                },
            ],
            workflow: None,
            privacy: PrivacyPolicy::default(),
        };
        std::fs::write(
            src_dir.join("skill.json"),
            serde_json::to_string_pretty(&pkg).unwrap(),
        )
        .unwrap();

        let exp = export_skill_bundle(&src_dir, &out_file, RedactOptions::default())
            .expect("export should succeed");
        assert_eq!(exp.blurred_images, 1);
        assert!(exp.redacted_fields >= 3);

        let imp = import_skill_bundle(&out_file, &dst_root).expect("import should succeed");
        let imp_dir = std::path::PathBuf::from(&imp.skill_dir);
        assert!(!imp_dir.join("session.json").exists(), "session.json must never be exported");
        assert!(!imp_dir.join("patches/step-01.json").exists(), "patches must never be exported");

        let imported_json = std::fs::read_to_string(imp_dir.join("skill.json")).unwrap();
        assert!(!imported_json.contains("DemoUser"));
        assert!(!imported_json.contains("alice@test.com"));
        assert!(!imported_json.contains("sk-1234567890"));

        // Verify top-left pixel (far outside focus box at bottom-right) was blurred to ~130 gray,
        // while pixel inside focus box (165, 90) kept its original sharp stripe value.
        let blurred_ctx = RgbaFrame::load_png(&imp_dir.join("assets/step-01-context.png")).unwrap();
        let tl_r = blurred_ctx.rgba[0];
        assert!((110..=150).contains(&tl_r), "expected blurred gray outside focus, got {tl_r}");
        let focus_idx = ((90 * 200 + 165) * 4) as usize;
        let focus_r = blurred_ctx.rgba[focus_idx];
        assert!(focus_r == 20 || focus_r == 240, "expected sharp pixel inside focus, got {focus_r}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hotkey_parser_normalizes_valid_chords_and_rejects_plain_typing() {
        use crate::hotkey::parse_hotkey;

        let p1 = parse_hotkey("ctrl + alt + space").expect("valid chord");
        assert_eq!(p1.canonical, "Ctrl+Alt+Space");
        assert_eq!(p1.vk, 0x20);

        let p2 = parse_hotkey("alt+shift+p").expect("valid chord");
        assert_eq!(p2.canonical, "Alt+Shift+P");
        assert_eq!(p2.vk, u32::from(b'P'));

        let p3 = parse_hotkey("Shift+F8").expect("shift+fn allowed");
        assert_eq!(p3.canonical, "Shift+F8");

        assert!(parse_hotkey("Space").is_err(), "bare key must be rejected");
        assert!(
            parse_hotkey("Shift+A").is_err(),
            "shift+letter must be rejected to avoid shadowing typing"
        );
        assert!(parse_hotkey("Ctrl+Alt").is_err(), "missing main key");
    }

    #[test]
    fn desktop_app_detection_and_patch_new_app_override() {
        use pts_core::{
            AppMatch, LocatorBundle, MouseButton, RelRect, SafetyLevel, SkillStep, StepAction,
            VisualLocator,
        };

        use crate::replay::effective_step_app;
        use crate::window::is_desktop_app;

        let progman = AppMatch {
            process: "explorer.exe".into(),
            title_pattern: Some("Program Manager".into()),
            class_name: Some("Progman".into()),
        };
        let workerw = AppMatch {
            process: "explorer.exe".into(),
            title_pattern: None,
            class_name: Some("WorkerW".into()),
        };
        let folder_win = AppMatch {
            process: "explorer.exe".into(),
            title_pattern: Some("文档".into()),
            class_name: Some("CabinetWClass".into()),
        };
        assert!(is_desktop_app(&progman));
        assert!(is_desktop_app(&workerw));
        assert!(!is_desktop_app(&folder_win));

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join(format!("test-tmp-patch-app-{stamp}"));
        std::fs::create_dir_all(dir.join("patches")).unwrap();

        let step = SkillStep {
            id: "step-01".into(),
            intent: "双击打开终端".into(),
            spoken_note: None,
            action: StepAction::DoubleClick {
                button: MouseButton::Left,
            },
            locator: Some(LocatorBundle {
                app: AppMatch {
                    process: "wezterm-gui.exe".into(),
                    title_pattern: Some("powershell.exe".into()),
                    class_name: Some("org.wezfurlong.wezterm".into()),
                },
                uia: None,
                visual: VisualLocator {
                    ocr_text: None,
                    crop_path: None,
                    context_path: None,
                    rel_rect: RelRect {
                        x: 0.2,
                        y: 0.02,
                        width: 0.05,
                        height: 0.05,
                    },
                },
            }),
            safety: SafetyLevel::Safe,
        };

        // Without patch -> returns base app.
        assert_eq!(
            effective_step_app(&step, &dir).unwrap().process,
            "wezterm-gui.exe"
        );

        // With Tier 4 Teach-Once patch specifying new_app -> overrides to Desktop Progman.
        std::fs::write(
            dir.join("patches/step-01.json"),
            r#"{
              "step_id": "step-01",
              "healed_at_iso": "2026-12-01T15:50:00Z",
              "reason": "Tier 4",
              "new_app": {
                "process": "explorer.exe",
                "title_pattern": "Program Manager",
                "class_name": "Progman"
              },
              "new_rel_rect": { "x": 0.24, "y": 0.01, "width": 0.05, "height": 0.08 }
            }"#,
        )
        .unwrap();

        let eff = effective_step_app(&step, &dir).unwrap();
        assert_eq!(eff.process, "explorer.exe");
        assert!(is_desktop_app(&eff));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn terminal_process_detection_selects_safe_paste_chords() {
        use crate::replay::{is_terminal_process, terminal_paste_chord};

        assert!(is_terminal_process("wezterm-gui.exe"));
        assert_eq!(
            terminal_paste_chord("wezterm-gui.exe"),
            Some(&["Ctrl", "Shift", "V"][..])
        );
        assert_eq!(
            terminal_paste_chord("WindowsTerminal.exe"),
            Some(&["Ctrl", "Shift", "V"][..])
        );
        assert_eq!(
            terminal_paste_chord("mintty.exe"),
            Some(&["Shift", "Insert"][..])
        );
        assert!(!is_terminal_process("msedge.exe"));
        assert_eq!(terminal_paste_chord("msedge.exe"), None);
    }

    #[test]
    fn windows_search_app_detection_identifies_shell_flyouts() {
        use pts_core::AppMatch;

        use crate::window::{is_windows_search_app, is_windows_search_process};

        assert!(is_windows_search_process("SearchHost.exe"));
        assert!(is_windows_search_process("StartMenuExperienceHost.exe"));
        assert!(!is_windows_search_process("explorer.exe"));

        let search_app = AppMatch {
            process: "SearchHost.exe".into(),
            title_pattern: Some("搜索".into()),
            class_name: Some("Windows.UI.Core.CoreWindow".into()),
        };
        assert!(is_windows_search_app(&search_app));
    }

    #[test]
    fn search_launch_wait_and_uac_classification() {
        use pts_core::{
            AppMatch, LocatorBundle, MouseButton, RelRect, SafetyLevel, SkillStep, StepAction,
            UiaLocator, VisualLocator,
        };

        use crate::replay::{should_wait_for_launched_app, step_triggers_uac};

        let search_app = AppMatch {
            process: "SearchHost.exe".into(),
            title_pattern: Some("搜索".into()),
            class_name: Some("Windows.UI.Core.CoreWindow".into()),
        };
        let desktop_app = AppMatch {
            process: "explorer.exe".into(),
            title_pattern: Some("Program Manager".into()),
            class_name: Some("Progman".into()),
        };
        let mk_click = |id: &str, intent: &str, app: AppMatch, uia_name: Option<&str>| SkillStep {
            id: id.into(),
            intent: intent.into(),
            spoken_note: None,
            action: StepAction::Click {
                button: MouseButton::Left,
            },
            locator: Some(LocatorBundle {
                app,
                uia: uia_name.map(|n| UiaLocator {
                    control_type: "ListItem".into(),
                    name: Some(n.into()),
                    automation_id: Some("pp_RunAs".into()),
                    class_name: None,
                    aria_role: None,
                    ancestors: vec![],
                    is_blackbox_pane: false,
                }),
                visual: VisualLocator {
                    ocr_text: None,
                    crop_path: None,
                    context_path: None,
                    rel_rect: RelRect {
                        x: 0.5,
                        y: 0.5,
                        width: 0.1,
                        height: 0.05,
                    },
                },
            }),
            safety: SafetyLevel::Safe,
        };
        let type_pwd = SkillStep {
            id: "step-08".into(),
            intent: "输入pwd命令".into(),
            spoken_note: None,
            action: StepAction::TypeText { text: "pwd".into() },
            locator: None,
            safety: SafetyLevel::Safe,
        };

        let run_as = mk_click(
            "step-03",
            "点击搜索结果中的“以管理员身份运行”选项",
            search_app.clone(),
            Some("以管理员身份运行"),
        );
        assert!(step_triggers_uac(&run_as));
        let plain_open = mk_click("step-x", "点击打开", search_app.clone(), Some("打开"));
        // automation_id "pp_RunAs" alone still flags UAC.
        assert!(step_triggers_uac(&plain_open));
        let mut no_hint = plain_open.clone();
        if let Some(b) = no_hint.locator.as_mut() {
            b.uia = None;
        }
        assert!(!step_triggers_uac(&no_hint));

        let dir = std::env::temp_dir().join("pts-test-no-patches");
        // SearchHost click followed by non-search keyboard step -> must wait for launched app.
        assert!(should_wait_for_launched_app(&search_app, false, Some(&type_pwd), &dir));
        // SearchHost click followed by another SearchHost step -> no launch wait.
        let next_search = mk_click("step-04", "点击另一项", search_app.clone(), Some("打开"));
        assert!(!should_wait_for_launched_app(&search_app, false, Some(&next_search), &dir));
        // Desktop double-click launches app; desktop single click does not.
        assert!(should_wait_for_launched_app(&desktop_app, true, Some(&type_pwd), &dir));
        assert!(!should_wait_for_launched_app(&desktop_app, false, Some(&type_pwd), &dir));
        // Last step never waits.
        assert!(!should_wait_for_launched_app(&search_app, false, None, &dir));
    }

    #[test]
    fn elevation_sid_and_scheduled_task_xml_are_well_formed() {
        use std::path::Path;

        use crate::elevation::{build_elevated_task_xml, current_user_sid_string};

        let sid = current_user_sid_string().expect("should read current Windows user SID");
        assert!(sid.starts_with("S-1-5-"), "unexpected SID format: {sid}");

        let xml = build_elevated_task_xml(&sid, Path::new(r"D:\PTS & Tools\pts-desktop.exe"));
        assert!(xml.contains(&format!("<UserId>{sid}</UserId>")));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(xml.contains(r"<Command>D:\PTS &amp; Tools\pts-desktop.exe</Command>"));
        assert!(xml.contains("<Arguments>--from-scheduled-task</Arguments>"));
    }

    #[test]
    fn bundle_export_and_import_recursively_packs_and_remaps_subskills() {
        use crate::{export_skill_bundle, import_skill_bundle};
        use pts_core::{
            NodeErrorPolicy, NodeKind, NodePosition, PrivacyPolicy, RedactOptions, SkillPackage,
            TransformMode, WORKFLOW_SCHEMA_VERSION, WorkflowEdge, WorkflowGraph, WorkflowNode,
        };
        use std::collections::HashMap;
        use std::time::{SystemTime, UNIX_EPOCH};

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let src_root = std::env::temp_dir().join(format!("pts-bundle-src-{stamp}"));
        let dst_root = std::env::temp_dir().join(format!("pts-bundle-dst-{stamp}"));
        let child_dir = src_root.join("child-sub-1");
        let parent_dir = src_root.join("parent-flow-1");
        std::fs::create_dir_all(child_dir.join("assets")).unwrap();
        std::fs::create_dir_all(parent_dir.join("assets")).unwrap();

        let child_pkg = SkillPackage {
            schema_version: WORKFLOW_SCHEMA_VERSION,
            id: "child-sub-1".into(),
            name: "子流程".into(),
            description: "子流程描述".into(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            steps: Vec::new(),
            workflow: Some(WorkflowGraph {
                nodes: vec![
                    WorkflowNode {
                        id: "start".into(),
                        label: "开始".into(),
                        position: NodePosition::default(),
                        group_id: None,
                        parent_loop_id: None,
                        compiled: true,
                        error_policy: NodeErrorPolicy::default(),
                        kind: NodeKind::Start { inputs: Vec::new() },
                    },
                    WorkflowNode {
                        id: "tx".into(),
                        label: "变换".into(),
                        position: NodePosition::default(),
                        group_id: None,
                        parent_loop_id: None,
                        compiled: true,
                        error_policy: NodeErrorPolicy::default(),
                        kind: NodeKind::Transform {
                            mode: TransformMode::Template,
                            expr: "hi".into(),
                            pattern: None,
                            save_as: "res".into(),
                        },
                    },
                    WorkflowNode {
                        id: "end".into(),
                        label: "结束".into(),
                        position: NodePosition::default(),
                        group_id: None,
                        parent_loop_id: None,
                        compiled: true,
                        error_policy: NodeErrorPolicy::default(),
                        kind: NodeKind::End { outputs: Vec::new() },
                    },
                ],
                edges: vec![
                    WorkflowEdge {
                        id: "c1".into(),
                        source: "start".into(),
                        source_handle: "out".into(),
                        target: "tx".into(),
                        target_handle: "in".into(),
                    },
                    WorkflowEdge {
                        id: "c2".into(),
                        source: "tx".into(),
                        source_handle: "out".into(),
                        target: "end".into(),
                        target_handle: "in".into(),
                    },
                ],
                groups: Vec::new(),
            }),
            privacy: PrivacyPolicy::default(),
        };
        std::fs::write(
            child_dir.join("skill.json"),
            serde_json::to_string_pretty(&child_pkg).unwrap(),
        )
        .unwrap();

        let parent_pkg = SkillPackage {
            schema_version: WORKFLOW_SCHEMA_VERSION,
            id: "parent-flow-1".into(),
            name: "主流程".into(),
            description: "主流程调用子流程".into(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            steps: Vec::new(),
            workflow: Some(WorkflowGraph {
                nodes: vec![
                    WorkflowNode {
                        id: "start".into(),
                        label: "开始".into(),
                        position: NodePosition::default(),
                        group_id: None,
                        parent_loop_id: None,
                        compiled: true,
                        error_policy: NodeErrorPolicy::default(),
                        kind: NodeKind::Start { inputs: Vec::new() },
                    },
                    WorkflowNode {
                        id: "sub1".into(),
                        label: "调用子技能".into(),
                        position: NodePosition::default(),
                        group_id: None,
                        parent_loop_id: None,
                        compiled: true,
                        error_policy: NodeErrorPolicy::default(),
                        kind: NodeKind::SubSkill {
                            skill_id: "child-sub-1".into(),
                            input_bindings: HashMap::new(),
                            output_prefix: "sub".into(),
                        },
                    },
                    WorkflowNode {
                        id: "end".into(),
                        label: "结束".into(),
                        position: NodePosition::default(),
                        group_id: None,
                        parent_loop_id: None,
                        compiled: true,
                        error_policy: NodeErrorPolicy::default(),
                        kind: NodeKind::End { outputs: Vec::new() },
                    },
                ],
                edges: vec![
                    WorkflowEdge {
                        id: "p1".into(),
                        source: "start".into(),
                        source_handle: "out".into(),
                        target: "sub1".into(),
                        target_handle: "in".into(),
                    },
                    WorkflowEdge {
                        id: "p2".into(),
                        source: "sub1".into(),
                        source_handle: "out".into(),
                        target: "end".into(),
                        target_handle: "in".into(),
                    },
                ],
                groups: Vec::new(),
            }),
            privacy: PrivacyPolicy::default(),
        };
        std::fs::write(
            parent_dir.join("skill.json"),
            serde_json::to_string_pretty(&parent_pkg).unwrap(),
        )
        .unwrap();

        let archive = src_root.join("parent-flow-1.skill");
        let exp = export_skill_bundle(&parent_dir, &archive, RedactOptions::default()).unwrap();
        assert_eq!(exp.subskills_bundled, 1);

        let imp1 = import_skill_bundle(&archive, &dst_root).unwrap();
        assert_eq!(imp1.subskills_imported, 1);
        assert!(dst_root.join("child-sub-1").join("skill.json").is_file());

        // Second import into same root deduplicates child ID and remaps parent reference cleanly.
        let imp2 = import_skill_bundle(&archive, &dst_root).unwrap();
        assert_eq!(imp2.subskills_imported, 1);
        let imp2_pkg: SkillPackage = serde_json::from_str(
            &std::fs::read_to_string(std::path::Path::new(&imp2.skill_dir).join("skill.json"))
                .unwrap(),
        )
        .unwrap();
        let ref_id = imp2_pkg
            .workflow
            .unwrap()
            .nodes
            .into_iter()
            .find_map(|n| match n.kind {
                NodeKind::SubSkill { skill_id, .. } => Some(skill_id),
                _ => None,
            })
            .unwrap();
        assert_ne!(ref_id, "child-sub-1");
        assert!(dst_root.join(&ref_id).join("skill.json").is_file());

        let _ = std::fs::remove_dir_all(&src_root);
        let _ = std::fs::remove_dir_all(&dst_root);
    }
}
