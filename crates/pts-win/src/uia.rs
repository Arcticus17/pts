use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use pts_core::matcher::{UiaCandidate, score_uia_candidate};
use pts_core::{PtsError, RectPx, RelRect, UiaLocator};
use windows::core::{BSTR, VARIANT};
use windows::Win32::Foundation::{BOOL, CloseHandle, HANDLE, HWND, LPARAM, POINT};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoCreateInstance,
    CoInitializeEx, CoInitializeSecurity, CoUninitialize, EOAC_NONE, RPC_C_AUTHN_LEVEL_DEFAULT,
    RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
    IUIAutomationTextPattern, IUIAutomationValuePattern, TreeScope_Children,
    TreeScope_Descendants, UIA_AutomationIdPropertyId, UIA_ButtonControlTypeId,
    UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId, UIA_ControlTypePropertyId,
    UIA_CustomControlTypeId, UIA_DataItemControlTypeId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_GroupControlTypeId, UIA_HyperlinkControlTypeId,
    UIA_ImageControlTypeId, UIA_ListControlTypeId, UIA_ListItemControlTypeId,
    UIA_MenuBarControlTypeId, UIA_MenuControlTypeId, UIA_MenuItemControlTypeId,
    UIA_NamePropertyId, UIA_PaneControlTypeId, UIA_ScrollBarControlTypeId,
    UIA_SplitButtonControlTypeId, UIA_TabControlTypeId, UIA_TabItemControlTypeId,
    UIA_TableControlTypeId, UIA_TextControlTypeId, UIA_TextPatternId, UIA_ToolBarControlTypeId,
    UIA_TreeControlTypeId, UIA_TreeItemControlTypeId, UIA_ValuePatternId, UIA_WindowControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetWindowThreadProcessId,
};

use crate::window::{find_desktop_shell_windows, is_desktop_class_or_title};

const MAX_INSPECTED_ELEMENTS: i32 = 500;
const MIN_UIA_MATCH_SCORE: u32 = 45;

/// Result of inspecting a screen point with UI Automation.
#[derive(Debug, Clone)]
pub struct UiaInspectResult {
    pub locator: UiaLocator,
    pub element_rect: Option<RectPx>,
}

/// Result of searching for a target UIA element inside a window.
#[derive(Debug, Clone)]
pub struct UiaFindResult {
    pub candidate: UiaCandidate,
    pub score: u32,
    pub inspected_count: usize,
}

enum UiaCommand {
    InspectPoint {
        x: i32,
        y: i32,
        hwnd: Option<isize>,
        window_rect: RectPx,
        reply: Sender<Result<UiaInspectResult, PtsError>>,
    },
    FindTarget {
        hwnd: isize,
        target: UiaLocator,
        expected_rel: RelRect,
        window_rect: RectPx,
        reply: Sender<Result<Option<UiaFindResult>, PtsError>>,
    },
    IsFocusedPassword {
        reply: Sender<bool>,
    },
    FocusedInputValue {
        reply: Sender<Option<(String, bool)>>,
    },
    FocusedEditValueExact {
        reply: Sender<Option<String>>,
    },
    ReadTargetText {
        hwnd: isize,
        target: UiaLocator,
        expected_rel: RelRect,
        window_rect: RectPx,
        reply: Sender<Result<Option<String>, PtsError>>,
    },
    Shutdown,
}

/// Maps Windows `UIA_*ControlTypeId` constants to readable names.
pub fn control_type_name(id: i32) -> &'static str {
    if id == UIA_ButtonControlTypeId.0 {
        "Button"
    } else if id == UIA_CheckBoxControlTypeId.0 {
        "CheckBox"
    } else if id == UIA_ComboBoxControlTypeId.0 {
        "ComboBox"
    } else if id == UIA_EditControlTypeId.0 {
        "Edit"
    } else if id == UIA_HyperlinkControlTypeId.0 {
        "Hyperlink"
    } else if id == UIA_ImageControlTypeId.0 {
        "Image"
    } else if id == UIA_ListItemControlTypeId.0 {
        "ListItem"
    } else if id == UIA_ListControlTypeId.0 {
        "List"
    } else if id == UIA_MenuControlTypeId.0 {
        "Menu"
    } else if id == UIA_MenuBarControlTypeId.0 {
        "MenuBar"
    } else if id == UIA_MenuItemControlTypeId.0 {
        "MenuItem"
    } else if id == UIA_ScrollBarControlTypeId.0 {
        "ScrollBar"
    } else if id == UIA_TabControlTypeId.0 {
        "Tab"
    } else if id == UIA_TabItemControlTypeId.0 {
        "TabItem"
    } else if id == UIA_TextControlTypeId.0 {
        "Text"
    } else if id == UIA_ToolBarControlTypeId.0 {
        "ToolBar"
    } else if id == UIA_TreeControlTypeId.0 {
        "Tree"
    } else if id == UIA_TreeItemControlTypeId.0 {
        "TreeItem"
    } else if id == UIA_CustomControlTypeId.0 {
        "Custom"
    } else if id == UIA_GroupControlTypeId.0 {
        "Group"
    } else if id == UIA_DocumentControlTypeId.0 {
        "Document"
    } else if id == UIA_SplitButtonControlTypeId.0 {
        "SplitButton"
    } else if id == UIA_WindowControlTypeId.0 {
        "Window"
    } else if id == UIA_PaneControlTypeId.0 {
        "Pane"
    } else if id == UIA_TableControlTypeId.0 {
        "Table"
    } else if id == UIA_DataItemControlTypeId.0 {
        "DataItem"
    } else {
        "Unknown"
    }
}

fn control_type_id_from_name(name: &str) -> Option<i32> {
    match name {
        "Button" => Some(UIA_ButtonControlTypeId.0),
        "CheckBox" => Some(UIA_CheckBoxControlTypeId.0),
        "ComboBox" => Some(UIA_ComboBoxControlTypeId.0),
        "Edit" => Some(UIA_EditControlTypeId.0),
        "Hyperlink" => Some(UIA_HyperlinkControlTypeId.0),
        "Image" => Some(UIA_ImageControlTypeId.0),
        "ListItem" => Some(UIA_ListItemControlTypeId.0),
        "List" => Some(UIA_ListControlTypeId.0),
        "Menu" => Some(UIA_MenuControlTypeId.0),
        "MenuBar" => Some(UIA_MenuBarControlTypeId.0),
        "MenuItem" => Some(UIA_MenuItemControlTypeId.0),
        "ScrollBar" => Some(UIA_ScrollBarControlTypeId.0),
        "Tab" => Some(UIA_TabControlTypeId.0),
        "TabItem" => Some(UIA_TabItemControlTypeId.0),
        "Text" => Some(UIA_TextControlTypeId.0),
        "ToolBar" => Some(UIA_ToolBarControlTypeId.0),
        "Tree" => Some(UIA_TreeControlTypeId.0),
        "TreeItem" => Some(UIA_TreeItemControlTypeId.0),
        "Custom" => Some(UIA_CustomControlTypeId.0),
        "Group" => Some(UIA_GroupControlTypeId.0),
        "Document" => Some(UIA_DocumentControlTypeId.0),
        "SplitButton" => Some(UIA_SplitButtonControlTypeId.0),
        "Window" => Some(UIA_WindowControlTypeId.0),
        "Pane" => Some(UIA_PaneControlTypeId.0),
        "Table" => Some(UIA_TableControlTypeId.0),
        "DataItem" => Some(UIA_DataItemControlTypeId.0),
        _ => None,
    }
}

fn opt_non_empty(s: String) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

unsafe fn read_element_locator(
    automation: &IUIAutomation,
    el: &IUIAutomationElement,
    include_ancestors: bool,
    window_rect: Option<&RectPx>,
) -> (UiaLocator, Option<RectPx>) {
    let ct_id = el.CurrentControlType().map(|c| c.0).unwrap_or(0);
    let control_type = control_type_name(ct_id).to_string();
    let name = el
        .CurrentName()
        .ok()
        .and_then(|b| opt_non_empty(b.to_string()));
    let automation_id = el
        .CurrentAutomationId()
        .ok()
        .and_then(|b| opt_non_empty(b.to_string()));
    let class_name = el
        .CurrentClassName()
        .ok()
        .and_then(|b| opt_non_empty(b.to_string()));
    let aria_role = el
        .CurrentAriaRole()
        .ok()
        .and_then(|b| opt_non_empty(b.to_string()));

    let element_rect = el.CurrentBoundingRectangle().ok().and_then(|rc| {
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w > 0 && h > 0 {
            Some(RectPx {
                x: rc.left,
                y: rc.top,
                width: w,
                height: h,
            })
        } else {
            None
        }
    });

    let mut ancestors = Vec::new();
    if include_ancestors {
        if let Ok(walker) = automation.ControlViewWalker() {
            let mut cur = el.clone();
            for _ in 0..5 {
                let Ok(parent) = walker.GetParentElement(&cur) else {
                    break;
                };
                let p_ct = parent
                    .CurrentControlType()
                    .map(|c| control_type_name(c.0))
                    .unwrap_or("Unknown");
                let p_name = parent
                    .CurrentName()
                    .ok()
                    .and_then(|b| opt_non_empty(b.to_string()));
                let desc = match p_name {
                    Some(n) => format!("{p_ct}:{n}"),
                    None => p_ct.to_string(),
                };
                ancestors.push(desc);
                if p_ct == "Window" {
                    break;
                }
                cur = parent;
            }
        }
    }

    let oversized = match (element_rect, window_rect) {
        (Some(er), Some(wr)) => er.is_oversized_in(wr, 0.40),
        _ => false,
    };
    let empty_pane = control_type == "Pane" && name.is_none() && automation_id.is_none();

    let locator = UiaLocator {
        control_type,
        name,
        automation_id,
        class_name,
        aria_role,
        ancestors,
        is_blackbox_pane: oversized || empty_pane,
    };

    (locator, element_rect)
}

const MAX_HANDLE_INSPECT_ELEMENTS: i32 = 600;
const MAX_DESKTOP_ICON_ELEMENTS: i32 = 800;

fn rect_contains(rect: &RectPx, x: i32, y: i32) -> bool {
    x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
}

/// If `hwnd_raw` is a Windows Desktop host (`Progman` / `WorkerW` / `SHELLDLL_DefView`),
/// returns the child `SysListView32` handle hosting desktop icons and `true`.
unsafe fn resolve_uia_root_hwnd(hwnd_raw: isize) -> (isize, bool) {
    let mut cls_buf = [0u16; 128];
    let len = GetClassNameW(HWND(hwnd_raw as *mut _), &mut cls_buf);
    let cls = String::from_utf16_lossy(&cls_buf[..len.max(0) as usize]);
    if is_desktop_class_or_title(&cls, "") {
        if let Some(shell) = find_desktop_shell_windows() {
            return (shell.list_view_hwnd, true);
        }
    }
    (hwnd_raw, false)
}

unsafe fn inspect_point_via_handle(
    automation: &IUIAutomation,
    hwnd_raw: isize,
    x: i32,
    y: i32,
    window_rect: RectPx,
    direct_children_only: bool,
) -> Result<UiaInspectResult, PtsError> {
    let root = automation
        .ElementFromHandle(HWND(hwnd_raw as *mut _))
        .map_err(|e| PtsError::CaptureFailed(format!("ElementFromHandle({hwnd_raw}) failed: {e}")))?;

    let scope = if direct_children_only {
        TreeScope_Children
    } else {
        TreeScope_Descendants
    };
    let cap_limit = if direct_children_only {
        MAX_DESKTOP_ICON_ELEMENTS
    } else {
        MAX_HANDLE_INSPECT_ELEMENTS
    };

    let mut chosen: Option<(i64, UiaLocator, Option<RectPx>)> = None;
    if let Ok(cond) = automation.CreateTrueCondition() {
        if let Ok(array) = root.FindAll(scope, &cond) {
            let cap = array.Length().unwrap_or(0).min(cap_limit);
            for idx in 0..cap {
                let Ok(el) = array.GetElement(idx) else {
                    continue;
                };
                let (locator, rect_opt) =
                    read_element_locator(automation, &el, false, Some(&window_rect));
                let Some(rect) = rect_opt else {
                    continue;
                };
                if !rect_contains(&rect, x, y) {
                    continue;
                }
                let area = rect.area();
                if chosen.as_ref().is_none_or(|(best_area, _, _)| area < *best_area) {
                    chosen = Some((area, locator, Some(rect)));
                }
            }
        }
    }

    if let Some((_, locator, element_rect)) = chosen {
        return Ok(UiaInspectResult {
            locator,
            element_rect,
        });
    }

    let (locator, element_rect) = read_element_locator(automation, &root, false, Some(&window_rect));
    Ok(UiaInspectResult {
        locator,
        element_rect,
    })
}

unsafe fn inspect_point_impl(
    automation: &IUIAutomation,
    x: i32,
    y: i32,
    hwnd: Option<isize>,
    window_rect: RectPx,
) -> Result<UiaInspectResult, PtsError> {
    // For Windows Desktop (`Progman` / `WorkerW`), bypass click-through fullscreen overlays such
    // as `NVIDIA GeForce Overlay DT` by querying the `SysListView32` icon listview directly.
    if let Some(h) = hwnd {
        let (resolved_hwnd, is_desktop_lv) = resolve_uia_root_hwnd(h);
        if is_desktop_lv {
            if let Ok(res) =
                inspect_point_via_handle(automation, resolved_hwnd, x, y, window_rect, true)
            {
                return Ok(res);
            }
        }
    }

    let target_pid = hwnd.map(|h| {
        let mut pid = 0u32;
        GetWindowThreadProcessId(HWND(h as *mut _), Some(&mut pid));
        pid
    });

    match automation.ElementFromPoint(POINT { x, y }) {
        Ok(el) => {
            // If `ElementFromPoint` was intercepted by an unrelated click-through overlay window
            // (different PID, e.g. NVIDIA GeForce Overlay / Game Bar), inspect the target HWND
            // directly so we capture the true UI control underneath.
            let el_pid = el.CurrentProcessId().ok().map(|p| p as u32).unwrap_or(0);
            if let (Some(h), Some(tpid)) = (hwnd, target_pid) {
                if tpid != 0 && el_pid != 0 && el_pid != tpid {
                    let (resolved_hwnd, is_desktop_lv) = resolve_uia_root_hwnd(h);
                    if let Ok(fallback) = inspect_point_via_handle(
                        automation,
                        resolved_hwnd,
                        x,
                        y,
                        window_rect,
                        is_desktop_lv,
                    ) {
                        return Ok(fallback);
                    }
                }
            }

            let (locator, element_rect) =
                read_element_locator(automation, &el, true, Some(&window_rect));
            Ok(UiaInspectResult {
                locator,
                element_rect,
            })
        }
        Err(point_err) => {
            if let Some(h) = hwnd {
                let (resolved_hwnd, is_desktop_lv) = resolve_uia_root_hwnd(h);
                if let Ok(fallback) = inspect_point_via_handle(
                    automation,
                    resolved_hwnd,
                    x,
                    y,
                    window_rect,
                    is_desktop_lv,
                ) {
                    return Ok(fallback);
                }
            }
            Err(PtsError::CaptureFailed(format!(
                "ElementFromPoint({x}, {y}) failed: {point_err}"
            )))
        }
    }
}

unsafe fn scan_condition(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    condition: &IUIAutomationCondition,
    target: &UiaLocator,
    expected_rel: &RelRect,
    window_rect: &RectPx,
    cap_limit: i32,
    include_ancestors: bool,
) -> Result<Option<UiaFindResult>, PtsError> {
    let array = root
        .FindAll(TreeScope_Descendants, condition)
        .map_err(|e| PtsError::LocatorNotFound(format!("UIA FindAll failed: {e}")))?;
    let total = array.Length().unwrap_or(0);
    let cap = total.min(cap_limit);
    if cap <= 0 {
        return Ok(None);
    }

    let mut best: Option<(u32, UiaCandidate)> = None;
    for idx in 0..cap {
        let Ok(el) = array.GetElement(idx) else {
            continue;
        };
        let (locator, rect_opt) = read_element_locator(automation, &el, include_ancestors, None);
        let Some(rect) = rect_opt else {
            continue;
        };
        let candidate = UiaCandidate { locator, rect };
        let score = score_uia_candidate(target, expected_rel, window_rect, &candidate);
        if best.as_ref().is_none_or(|(b_score, _)| score > *b_score) {
            best = Some((score, candidate));
        }
    }

    Ok(best.and_then(|(score, candidate)| {
        if score >= MIN_UIA_MATCH_SCORE {
            Some(UiaFindResult {
                candidate,
                score,
                inspected_count: cap as usize,
            })
        } else {
            None
        }
    }))
}

unsafe fn extract_element_text(el: &IUIAutomationElement) -> Option<String> {
    if let Ok(vp) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
        if let Ok(val) = vp.CurrentValue() {
            let s = val.to_string();
            if !s.trim().is_empty() {
                return Some(s);
            }
        }
    }
    if let Ok(tp) = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
        if let Ok(range) = tp.DocumentRange() {
            if let Ok(val) = range.GetText(4096) {
                let s = val.to_string().trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
    }
    el.CurrentName()
        .ok()
        .map(|b| b.to_string().trim().to_string())
        .filter(|s| !s.is_empty())
}

unsafe fn read_target_text_under_root(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    target: &UiaLocator,
    expected_rel: &RelRect,
    window_rect: &RectPx,
) -> Result<Option<String>, PtsError> {
    let cond = match control_type_id_from_name(&target.control_type) {
        Some(ct_id) => {
            let variant = VARIANT::from(ct_id);
            automation
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &variant)
                .map_err(|e| PtsError::CaptureFailed(format!("CreatePropertyCondition failed: {e}")))?
        }
        None => automation
            .CreateTrueCondition()
            .map_err(|e| PtsError::CaptureFailed(format!("CreateTrueCondition failed: {e}")))?,
    };
    let array = root
        .FindAll(TreeScope_Descendants, &cond)
        .map_err(|e| PtsError::LocatorNotFound(format!("UIA FindAll failed: {e}")))?;
    let total = array.Length().unwrap_or(0).min(MAX_INSPECTED_ELEMENTS);
    let mut best: Option<(u32, IUIAutomationElement)> = None;
    for idx in 0..total {
        let Ok(el) = array.GetElement(idx) else {
            continue;
        };
        let (locator, rect_opt) = read_element_locator(automation, &el, false, None);
        let Some(rect) = rect_opt else {
            continue;
        };
        let candidate = UiaCandidate { locator, rect };
        let score = score_uia_candidate(target, expected_rel, window_rect, &candidate);
        if best.as_ref().is_none_or(|(b_score, _)| score > *b_score) {
            best = Some((score, el));
        }
    }
    if let Some((score, el)) = best {
        if score >= MIN_UIA_MATCH_SCORE {
            return Ok(extract_element_text(&el));
        }
    }
    Ok(None)
}

unsafe fn read_target_text_impl(
    automation: &IUIAutomation,
    hwnd_raw: isize,
    target: &UiaLocator,
    expected_rel: &RelRect,
    window_rect: &RectPx,
) -> Result<Option<String>, PtsError> {
    let (effective_hwnd, _) = resolve_uia_root_hwnd(hwnd_raw);
    let root = automation
        .ElementFromHandle(HWND(effective_hwnd as *mut _))
        .map_err(|e| PtsError::LocatorNotFound(format!("ElementFromHandle failed: {e}")))?;
    if let Some(txt) =
        read_target_text_under_root(automation, &root, target, expected_rel, window_rect)?
    {
        return Ok(Some(txt));
    }
    for child_hwnd in collect_hosted_child_hwnds(effective_hwnd) {
        if let Ok(child_root) = automation.ElementFromHandle(HWND(child_hwnd as *mut _)) {
            if let Ok(Some(txt)) = read_target_text_under_root(
                automation,
                &child_root,
                target,
                expected_rel,
                window_rect,
            ) {
                return Ok(Some(txt));
            }
        }
    }
    Ok(None)
}

unsafe fn find_target_under_root(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    target: &UiaLocator,
    expected_rel: &RelRect,
    window_rect: &RectPx,
) -> Result<Option<UiaFindResult>, PtsError> {
    let ct_cond = match control_type_id_from_name(&target.control_type) {
        Some(ct_id) => {
            let variant = VARIANT::from(ct_id);
            Some(
                automation
                    .CreatePropertyCondition(UIA_ControlTypePropertyId, &variant)
                    .map_err(|e| {
                        PtsError::CaptureFailed(format!("CreatePropertyCondition failed: {e}"))
                    })?,
            )
        }
        None => None,
    };

    // Fast Path A: exact AutomationId (+ ControlType, then AutomationId-only if WebView2 remapped tag).
    if let Some(aid) = target
        .automation_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let aid_var = VARIANT::from(BSTR::from(aid));
        if let Ok(aid_cond) =
            automation.CreatePropertyCondition(UIA_AutomationIdPropertyId, &aid_var)
        {
            if let Some(ct) = &ct_cond {
                if let Ok(and_cond) = automation.CreateAndCondition(ct, &aid_cond) {
                    if let Ok(Some(hit)) = scan_condition(
                        automation,
                        root,
                        &and_cond,
                        target,
                        expected_rel,
                        window_rect,
                        20,
                        !target.ancestors.is_empty(),
                    ) {
                        return Ok(Some(hit));
                    }
                }
            }
            if let Ok(Some(hit)) = scan_condition(
                automation,
                root,
                &aid_cond,
                target,
                expected_rel,
                window_rect,
                20,
                !target.ancestors.is_empty(),
            ) {
                return Ok(Some(hit));
            }
        }
    }

    // Fast Path B: exact Name (+ ControlType, then Name-only across ControlTypes for WebView2 items).
    if let Some(name) = target
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= 200)
    {
        let name_var = VARIANT::from(BSTR::from(name));
        if let Ok(name_cond) = automation.CreatePropertyCondition(UIA_NamePropertyId, &name_var) {
            if let Some(ct) = &ct_cond {
                if let Ok(and_cond) = automation.CreateAndCondition(ct, &name_cond) {
                    if let Ok(Some(hit)) = scan_condition(
                        automation,
                        root,
                        &and_cond,
                        target,
                        expected_rel,
                        window_rect,
                        30,
                        !target.ancestors.is_empty(),
                    ) {
                        return Ok(Some(hit));
                    }
                }
            }
            if let Ok(Some(hit)) = scan_condition(
                automation,
                root,
                &name_cond,
                target,
                expected_rel,
                window_rect,
                30,
                !target.ancestors.is_empty(),
            ) {
                return Ok(Some(hit));
            }
        }
    }

    // Slow fallback: broad ControlType scan without expensive per-element ancestor walks.
    let broad_cond = match ct_cond {
        Some(ct) => ct,
        None => automation
            .CreateTrueCondition()
            .map_err(|e| PtsError::CaptureFailed(format!("CreateTrueCondition failed: {e}")))?,
    };
    scan_condition(
        automation,
        root,
        &broad_cond,
        target,
        expected_rel,
        window_rect,
        MAX_INSPECTED_ELEMENTS,
        false,
    )
}

unsafe fn collect_hosted_child_hwnds(parent_raw: isize) -> Vec<isize> {
    unsafe extern "system" fn enum_child(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let out = &mut *(lparam.0 as *mut Vec<isize>);
        if out.len() >= 8 {
            return BOOL(0);
        }
        let mut cls_buf = [0u16; 128];
        let len = GetClassNameW(hwnd, &mut cls_buf);
        let cls = String::from_utf16_lossy(&cls_buf[..len.max(0) as usize]);
        let lower = cls.to_ascii_lowercase();
        if lower.contains("chrome_renderwidgethosthwnd")
            || lower.contains("chrome_widgetwin")
            || lower.contains("inputsite")
            || lower.contains("webview")
        {
            out.push(hwnd.0 as isize);
        }
        BOOL(1)
    }

    let mut children: Vec<isize> = Vec::new();
    let _ = EnumChildWindows(
        HWND(parent_raw as *mut _),
        Some(enum_child),
        LPARAM(&mut children as *mut Vec<isize> as isize),
    );
    children
}

unsafe fn find_target_impl(
    automation: &IUIAutomation,
    hwnd_raw: isize,
    target: &UiaLocator,
    expected_rel: &RelRect,
    window_rect: &RectPx,
) -> Result<Option<UiaFindResult>, PtsError> {
    let (effective_hwnd, _) = resolve_uia_root_hwnd(hwnd_raw);
    let root = automation
        .ElementFromHandle(HWND(effective_hwnd as *mut _))
        .map_err(|e| PtsError::LocatorNotFound(format!("ElementFromHandle failed: {e}")))?;

    if let Some(hit) =
        find_target_under_root(automation, &root, target, expected_rel, window_rect)?
    {
        return Ok(Some(hit));
    }

    // For XAML/CoreWindow shells hosting out-of-process WebView2 (`SearchHost.exe`, Widgets, etc.),
    // also probe embedded Chromium / InputSite child HWNDs directly if the outer root scan missed.
    for child_hwnd in collect_hosted_child_hwnds(effective_hwnd) {
        if let Ok(child_root) = automation.ElementFromHandle(HWND(child_hwnd as *mut _)) {
            if let Ok(Some(hit)) = find_target_under_root(
                automation,
                &child_root,
                target,
                expected_rel,
                window_rect,
            ) {
                return Ok(Some(hit));
            }
        }
    }

    Ok(None)
}

fn run_worker_loop(rx: Receiver<UiaCommand>, ready_tx: Sender<Result<(), PtsError>>) {
    unsafe {
        let init_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        if init_hr.is_err() {
            let _ = ready_tx.send(Err(PtsError::CaptureFailed(format!(
                "CoInitializeEx failed: {:?}",
                init_hr
            ))));
            return;
        }
        let _ = CoInitializeSecurity(
            PSECURITY_DESCRIPTOR::default(),
            -1,
            None,
            None,
            RPC_C_AUTHN_LEVEL_DEFAULT,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
            None,
        );
        let automation: IUIAutomation = match CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
        {
            Ok(instance) => instance,
            Err(e) => {
                CoUninitialize();
                let _ = ready_tx.send(Err(PtsError::CaptureFailed(format!(
                    "CoCreateInstance(CUIAutomation8/CUIAutomation) failed: {e}"
                ))));
                return;
            }
        };
        let _ = ready_tx.send(Ok(()));

        while let Ok(cmd) = rx.recv() {
            match cmd {
                UiaCommand::InspectPoint {
                    x,
                    y,
                    hwnd,
                    window_rect,
                    reply,
                } => {
                    let res = inspect_point_impl(&automation, x, y, hwnd, window_rect);
                    let _ = reply.send(res);
                }
                UiaCommand::FindTarget {
                    hwnd,
                    target,
                    expected_rel,
                    window_rect,
                    reply,
                } => {
                    let res =
                        find_target_impl(&automation, hwnd, &target, &expected_rel, &window_rect);
                    let _ = reply.send(res);
                }
                UiaCommand::IsFocusedPassword { reply } => {
                    let is_pw = automation
                        .GetFocusedElement()
                        .ok()
                        .and_then(|el| el.CurrentIsPassword().ok())
                        .is_some_and(|b| b.as_bool());
                    let _ = reply.send(is_pw);
                }
                UiaCommand::FocusedInputValue { reply } => {
                    let result = automation.GetFocusedElement().ok().and_then(|el| {
                        let is_pw = el
                            .CurrentIsPassword()
                            .ok()
                            .is_some_and(|b| b.as_bool());
                        if is_pw {
                            return Some((String::new(), true));
                        }
                        let ct = el.CurrentControlType().map(|c| c.0).unwrap_or(0);
                        let is_input = ct == UIA_EditControlTypeId.0
                            || ct == UIA_ComboBoxControlTypeId.0
                            || ct == UIA_DocumentControlTypeId.0
                            || ct == UIA_GroupControlTypeId.0;
                        if !is_input {
                            return None;
                        }

                        // 1. Standard Win32 / HTML <input> ValuePattern
                        if let Ok(vp) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
                            if let Ok(val) = vp.CurrentValue() {
                                let text = val.to_string();
                                if !text.trim().is_empty() {
                                    return Some((text, false));
                                }
                            }
                        }

                        // 2. Rich editors / Electron contenteditable (Trae, VS Code, ChatGPT, WeChat)
                        if let Ok(tp) = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
                            if let Ok(range) = tp.DocumentRange() {
                                if let Ok(val) = range.GetText(512) {
                                    let text = val.to_string().trim().to_string();
                                    // Avoid capturing huge full-page documents; only keep short input text.
                                    let line_count = text.lines().count();
                                    if !text.is_empty() && text.chars().count() <= 300 && line_count <= 6 {
                                        return Some((text, false));
                                    }
                                }
                            }
                        }
                        None
                    });
                    let _ = reply.send(result);
                }
                UiaCommand::FocusedEditValueExact { reply } => {
                    let result = automation.GetFocusedElement().ok().and_then(|el| {
                        let is_pw = el
                            .CurrentIsPassword()
                            .ok()
                            .is_some_and(|b| b.as_bool());
                        if is_pw {
                            return None;
                        }
                        let ct = el.CurrentControlType().map(|c| c.0).unwrap_or(0);
                        if ct != UIA_EditControlTypeId.0 && ct != UIA_ComboBoxControlTypeId.0 {
                            return None;
                        }
                        el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                            .ok()
                            .and_then(|vp| vp.CurrentValue().ok())
                            .map(|b| b.to_string())
                    });
                    let _ = reply.send(result);
                }
                UiaCommand::ReadTargetText {
                    hwnd,
                    target,
                    expected_rel,
                    window_rect,
                    reply,
                } => {
                    let res = read_target_text_impl(
                        &automation,
                        hwnd,
                        &target,
                        &expected_rel,
                        &window_rect,
                    );
                    let _ = reply.send(res);
                }
                UiaCommand::Shutdown => break,
            }
        }

        drop(automation);
        CoUninitialize();
    }
}

/// Dedicated MTA COM thread hosting `IUIAutomation` so hook callbacks and callers
/// never violate COM apartment affinity.
pub struct UiaWorker {
    tx: Sender<UiaCommand>,
    handle: Option<JoinHandle<()>>,
}

impl UiaWorker {
    /// Spawns the MTA COM worker thread and initializes `CUIAutomation`.
    pub fn spawn() -> Result<Self, PtsError> {
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let handle = thread::spawn(move || run_worker_loop(rx, ready_tx));
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                tx,
                handle: Some(handle),
            }),
            Ok(Err(err)) => {
                let _ = handle.join();
                Err(err)
            }
            Err(_) => {
                let _ = handle.join();
                Err(PtsError::CaptureFailed(
                    "UIA worker thread terminated during startup".into(),
                ))
            }
        }
    }

    /// Inspects the UIA element under screen coordinates `(x, y)`, falling back to
    /// `ElementFromHandle` bounded tree hit-testing if `ElementFromPoint` fails.
    pub fn inspect_point(
        &self,
        x: i32,
        y: i32,
        hwnd: Option<isize>,
        window_rect: RectPx,
    ) -> Result<UiaInspectResult, PtsError> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(UiaCommand::InspectPoint {
                x,
                y,
                hwnd,
                window_rect,
                reply: reply_tx,
            })
            .map_err(|_| PtsError::CaptureFailed("UIA worker channel closed".into()))?;
        reply_rx
            .recv()
            .map_err(|_| PtsError::CaptureFailed("UIA worker failed to reply".into()))?
    }

    /// Searches descendants of `hwnd` for the best match to `target`.
    pub fn find_target(
        &self,
        hwnd: isize,
        target: &UiaLocator,
        expected_rel: &RelRect,
        window_rect: &RectPx,
    ) -> Result<Option<UiaFindResult>, PtsError> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(UiaCommand::FindTarget {
                hwnd,
                target: target.clone(),
                expected_rel: *expected_rel,
                window_rect: *window_rect,
                reply: reply_tx,
            })
            .map_err(|_| PtsError::CaptureFailed("UIA worker channel closed".into()))?;
        reply_rx
            .recv()
            .map_err(|_| PtsError::CaptureFailed("UIA worker failed to reply".into()))?
    }

    /// Returns `true` when the currently focused Windows UIA element is a password input.
    pub fn is_focused_password(&self) -> bool {
        let (reply_tx, reply_rx) = mpsc::channel();
        if self
            .tx
            .send(UiaCommand::IsFocusedPassword { reply: reply_tx })
            .is_err()
        {
            return false;
        }
        reply_rx.recv().unwrap_or(false)
    }

    /// Reads the committed text of the currently focused input control via UIA ValuePattern
    /// (captures composed Chinese/IME text; returns `(String::new(), true)` for password fields).
    pub fn focused_input_value(&self) -> Option<(String, bool)> {
        let (reply_tx, reply_rx) = mpsc::channel();
        if self
            .tx
            .send(UiaCommand::FocusedInputValue { reply: reply_tx })
            .is_err()
        {
            return None;
        }
        reply_rx.recv().ok().flatten()
    }

    /// Reads the exact `ValuePattern` text (including empty string `""`) when a non-password
    /// `Edit` or `ComboBox` control is focused, allowing exact change detection after typing.
    pub fn focused_edit_value_exact(&self) -> Option<String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        if self
            .tx
            .send(UiaCommand::FocusedEditValueExact { reply: reply_tx })
            .is_err()
        {
            return None;
        }
        reply_rx.recv().ok().flatten()
    }

    /// Reads visible text or input value from the best matching UIA element under `hwnd`.
    pub fn read_target_text(
        &self,
        hwnd: isize,
        target: &UiaLocator,
        expected_rel: &RelRect,
        window_rect: &RectPx,
    ) -> Result<Option<String>, PtsError> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(UiaCommand::ReadTargetText {
                hwnd,
                target: target.clone(),
                expected_rel: *expected_rel,
                window_rect: *window_rect,
                reply: reply_tx,
            })
            .map_err(|_| PtsError::CaptureFailed("UIA worker channel closed".into()))?;
        reply_rx
            .recv()
            .map_err(|_| PtsError::CaptureFailed("UIA worker failed to reply".into()))?
    }
}

impl Drop for UiaWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(UiaCommand::Shutdown);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Returns whether the current process token is UAC-elevated.
pub fn process_is_elevated() -> Option<bool> {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return None;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        if ok {
            Some(elevation.TokenIsElevated != 0)
        } else {
            None
        }
    }
}

fn describe_element(el: &IUIAutomationElement) -> String {
    unsafe {
        let ct = el
            .CurrentControlType()
            .map(|c| control_type_name(c.0))
            .unwrap_or("Unknown");
        let name = el
            .CurrentName()
            .ok()
            .map(|b| b.to_string())
            .unwrap_or_default();
        format!("type={ct} name={name:?}")
    }
}

fn run_uia_probe_case<F>(use_sta: bool, use_uia8: bool, op: F) -> String
where
    F: FnOnce(&IUIAutomation) -> Result<String, String> + Send + 'static,
{
    let handle = thread::spawn(move || unsafe {
        let coinit = if use_sta {
            COINIT_APARTMENTTHREADED
        } else {
            COINIT_MULTITHREADED
        };
        let hr = CoInitializeEx(None, coinit);
        if hr.is_err() {
            return format!("ERR CoInitializeEx({hr:?})");
        }
        let _ = CoInitializeSecurity(
            PSECURITY_DESCRIPTOR::default(),
            -1,
            None,
            None,
            RPC_C_AUTHN_LEVEL_DEFAULT,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
            None,
        );
        let clsid = if use_uia8 { &CUIAutomation8 } else { &CUIAutomation };
        let res = match CoCreateInstance::<_, IUIAutomation>(clsid, None, CLSCTX_INPROC_SERVER) {
            Ok(auto) => match op(&auto) {
                Ok(msg) => format!("OK ({msg})"),
                Err(err) => format!("ERR ({err})"),
            },
            Err(e) => format!("ERR CoCreateInstance({e})"),
        };
        CoUninitialize();
        res
    });
    handle
        .join()
        .unwrap_or_else(|_| "ERR (diagnostic thread panicked)".to_string())
}

/// Runs isolated COM/UIA diagnostics at `(x, y)` and `hwnd` to pinpoint `E_ACCESSDENIED` causes.
pub fn diagnose_uia_at(x: i32, y: i32, hwnd: isize) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let elevated = process_is_elevated()
        .map(|b| b.to_string())
        .unwrap_or_else(|| "unknown".into());
    rows.push((
        "ProcessContext".into(),
        format!("pid={} elevated={elevated}", std::process::id()),
    ));

    rows.push((
        "MTA + CUIAutomation8 + GetRootElement".into(),
        run_uia_probe_case(false, true, |auto| unsafe {
            let root = auto.GetRootElement().map_err(|e| e.to_string())?;
            Ok(describe_element(&root))
        }),
    ));
    rows.push((
        "MTA + CUIAutomation8 + ElementFromPoint".into(),
        run_uia_probe_case(false, true, move |auto| unsafe {
            let el = auto
                .ElementFromPoint(POINT { x, y })
                .map_err(|e| e.to_string())?;
            Ok(describe_element(&el))
        }),
    ));
    rows.push((
        "MTA + CUIAutomation8 + ElementFromHandle".into(),
        run_uia_probe_case(false, true, move |auto| unsafe {
            let el = auto
                .ElementFromHandle(HWND(hwnd as *mut _))
                .map_err(|e| e.to_string())?;
            Ok(describe_element(&el))
        }),
    ));
    rows.push((
        "STA + CUIAutomation + ElementFromPoint".into(),
        run_uia_probe_case(true, false, move |auto| unsafe {
            let el = auto
                .ElementFromPoint(POINT { x, y })
                .map_err(|e| e.to_string())?;
            Ok(describe_element(&el))
        }),
    ));
    rows.push((
        "STA + CUIAutomation + ElementFromHandle".into(),
        run_uia_probe_case(true, false, move |auto| unsafe {
            let el = auto
                .ElementFromHandle(HWND(hwnd as *mut _))
                .map_err(|e| e.to_string())?;
            Ok(describe_element(&el))
        }),
    ));

    rows
}
