use std::fs;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pts_core::PtsError;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{
    GetSidIdentifierAuthority, GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation,
    IsValidSid, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows::Win32::System::Threading::{
     GetCurrentProcess, NORMAL_PRIORITY_CLASS, OpenProcessToken, SetPriorityClass,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Canonical Windows Task Scheduler task name used for UAC-free subsequent launches once the
/// interactive user has explicitly approved Administrator elevation once.
pub const ELEVATED_TASK_NAME: &str = "PTS_LaunchElevated";

fn now_unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Ensures the current process runs at `NORMAL_PRIORITY_CLASS` (processes spawned on-demand by
/// Windows Task Scheduler otherwise default to `BELOW_NORMAL_PRIORITY_CLASS`).
pub fn set_normal_process_priority() {
    unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS);
    }
}

/// Formats the current process owner's Windows Security Identifier (`S-1-5-...`) using pure Win32
/// token inspection without spawning external processes or relying on localized account names.
pub fn current_user_sid_string() -> Result<String, PtsError> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
            .map_err(|e| PtsError::CaptureFailed(format!("OpenProcessToken failed: {e}")))?;

        let mut needed = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        if needed == 0 {
            let _ = CloseHandle(token);
            return Err(PtsError::CaptureFailed(
                "GetTokenInformation(TokenUser) returned 0 size".into(),
            ));
        }

        let mut buf = vec![0u8; needed as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            needed,
            &mut needed,
        );
        let _ = CloseHandle(token);
        ok.map_err(|e| PtsError::CaptureFailed(format!("GetTokenInformation failed: {e}")))?;

        let token_user = &*(buf.as_ptr() as *const TOKEN_USER);
        let sid = token_user.User.Sid;
        if !IsValidSid(sid).as_bool() {
            return Err(PtsError::CaptureFailed("Invalid process user SID".into()));
        }

        // First byte of a Windows SID structure is the revision (always 1).
        let revision = *(sid.0 as *const u8);
        let ident_auth = *GetSidIdentifierAuthority(sid);
        let mut auth_val: u64 = 0;
        for b in ident_auth.Value {
            auth_val = (auth_val << 8) | u64::from(b);
        }

        let sub_count = *GetSidSubAuthorityCount(sid) as u32;
        let mut out = format!("S-{revision}-{auth_val}");
        for idx in 0..sub_count {
            let sub = *GetSidSubAuthority(sid, idx);
            out.push_str(&format!("-{sub}"));
        }
        Ok(out)
    }
}

fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Builds the Task Scheduler 1.2 XML payload for an on-demand interactive `HighestAvailable` task.
pub fn build_elevated_task_xml(user_sid: &str, exe_path: &Path) -> String {
    let exe_str = exe_path
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string();
    let work_dir = exe_path
        .parent()
        .map(|p| {
            p.to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_string()
        })
        .unwrap_or_default();

    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>PTS (Products to Skills) on-demand elevated studio launcher</Description>
  </RegistrationInfo>
  <Triggers />
  <Principals>
    <Principal id="Author">
      <UserId>{sid}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{cmd}</Command>
      <Arguments>--from-scheduled-task</Arguments>
      <WorkingDirectory>{wd}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>"#,
        sid = xml_escape(user_sid),
        cmd = xml_escape(&exe_str),
        wd = xml_escape(&work_dir),
    )
}

fn encode_utf16le_with_bom(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(2 + text.len() * 2);
    bytes.extend_from_slice(&[0xFF, 0xFE]);
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// Registers or updates the per-user `HighestAvailable` on-demand Scheduled Task (must be called
/// from an elevated Administrator process).
pub fn register_elevated_scheduled_task(exe_path: &Path) -> Result<(), PtsError> {
    let user_sid = current_user_sid_string()?;
    let xml = build_elevated_task_xml(&user_sid, exe_path);
    let xml_bytes = encode_utf16le_with_bom(&xml);

    let temp_xml = std::env::temp_dir().join(format!(
        "pts-elevated-task-{}-{}.xml",
        std::process::id(),
        now_unix_ms()
    ));
    fs::write(&temp_xml, xml_bytes)
        .map_err(|e| PtsError::CaptureFailed(format!("write task XML failed: {e}")))?;

    let output = Command::new("schtasks.exe")
        .args([
            "/Create",
            "/TN",
            ELEVATED_TASK_NAME,
            "/XML",
            &temp_xml.to_string_lossy(),
            "/F",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let _ = fs::remove_file(&temp_xml);

    let out = output
        .map_err(|e| PtsError::CaptureFailed(format!("failed to invoke schtasks.exe: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(PtsError::CaptureFailed(format!(
            "schtasks /Create failed (code={:?}): {}",
            out.status.code(),
            stderr.trim()
        )));
    }
    Ok(())
}

/// Best-effort removal of the elevated Scheduled Task when the user disables automatic Admin mode.
pub fn remove_elevated_scheduled_task() {
    let _ = Command::new("schtasks.exe")
        .args(["/Delete", "/TN", ELEVATED_TASK_NAME, "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
}

/// Writes the current unix millisecond timestamp to `ack_path` so the non-elevated bootstrapper
/// knows the elevated instance has started and can exit cleanly without flashing a window.
pub fn write_elevated_launch_ack(ack_path: &Path) {
    let _ = fs::write(ack_path, now_unix_ms().to_string());
}

/// Triggers `PTS_LaunchElevated` via `schtasks.exe /Run` (zero UAC prompt) and waits up to
/// `timeout_ms` for the elevated instance to write a fresh timestamp to `ack_path`.
pub fn run_elevated_scheduled_task_and_wait_ack(ack_path: &Path, timeout_ms: u64) -> bool {
    let stamp = now_unix_ms();
    let Ok(out) = Command::new("schtasks.exe")
        .args(["/Run", "/TN", ELEVATED_TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if let Ok(raw) = fs::read_to_string(ack_path) {
            if let Ok(ack_ms) = raw.trim().parse::<u128>() {
                if ack_ms >= stamp {
                    return true;
                }
            }
        }
        thread::sleep(Duration::from_millis(35));
    }
    false
}
