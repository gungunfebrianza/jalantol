use super::*;

const ALL: &str = "browse,upload,restore,admin";
pub(super) fn validate(grants: &str) -> Result<()> {
    ensure!(
        grants == "status" || grants.split(',').all(|x| ALL.split(',').any(|g| g == x)),
        "Expected status or a list of browse,upload,restore,admin"
    );
    Ok(())
}
pub(super) fn allowed(grants: &str, op: &str) -> bool {
    let has = |cap| grants.split(',').any(|g| g == cap);
    match op {
        "status" | "policy" | "receipt" => true,
        "browse" | "thumb" | "inventory" | "diff" | "matches" => has("browse"),
        "preview" | "queue" | "new_version" | "allow" => has("upload") && has("browse"),
        "pause" | "resume" | "cancel" | "priority" | "run" | "remove" | "retry_all" | "reserve"
        | "lookup" => has("upload"),
        "manifest" | "version" | "restore" | "receive" | "space" | "verify" | "prove" => {
            has("restore")
        }
        "kit" => has("admin") && has("restore"),
        "audit" | "reconnect" | "open" | "scrub" => has("admin"),
        _ => false,
    }
}

impl Hub {
    pub(super) fn grants(&self, device: &str) -> Result<String> {
        if self.runtime.read_only {
            return Ok("status".into());
        }
        if self.coordinator.is_some() {
            return Ok(self.runtime.grants.clone().unwrap_or_else(|| ALL.into()));
        }
        Ok(self
            .config(&format!("grant:{device}"))?
            .unwrap_or_else(|| ALL.into()))
    }
    pub(super) fn authorize(&self, name: &str, op: &str) -> Result<()> {
        ensure!(
            self.config(&format!("revoked:{name}"))?.is_none(),
            "Access revoked"
        );
        ensure!(
            allowed(&self.grants(name)?, op),
            "Permission denied for {op} on {name}"
        );
        Ok(())
    }
    pub(super) fn step_up(&self, op: &str) -> Result<()> {
        let Some(action) = sensitive(op) else {
            return Ok(());
        };
        let _guard = self
            .runtime
            .auth_prompt
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Another authentication request is pending"))?;
        if releases(op) && !has_screen() {
            self.log("authorized", &format!("{op} ({NO_SCREEN})"));
            return Ok(());
        }
        let verified = verify_user(action);
        self.log(
            if verified.is_ok() {
                "authorized"
            } else {
                "authorization denied"
            },
            op,
        );
        verified
    }
}

/// What a step-up approves, worded to follow "jalantol is trying to" (the
/// Touch ID dialog) and "Jalantol wants to" (the other prompts). Some are
/// requested from another device over the dashboard, so the person at this
/// computer must see which action they approve. `None` for an operation
/// that needs no local approval.
pub(super) fn sensitive(op: &str) -> Option<&'static str> {
    Some(match op {
        "baper_pair" => "start backing up a project",
        "baper_stop" => "stop backing up a project",
        "baper_dashboard" => "open a project's backup dashboard",
        "baper_restore" => "restore a project from backup",
        "baper_cleanup" => "delete a project's backed-up files",
        "archive_local" => "move a local file to the trash",
        "apply_cleanup" => "move unused Drive files to the Drive trash",
        "apply_retention" => "prune the backup history",
        "kit" => "export the recovery kit",
        "revoke" => "revoke a device's access",
        "permissions" => "change a device's permissions",
        "reconnect" => "reconnect the Google account",
        "settings" => "change the Drive settings",
        "repair" => "repair damaged versions",
        "allow" => "upload files that look damaged by ransomware",
        "guard_off" => "turn off the ransomware guard of a folder",
        _ => return None,
    })
}

/// What a dashboard request needs approval for. Queueing an upload is only
/// sensitive when it passes the ransomware guard or turns it off.
pub(super) fn approval(v: &Value) -> Result<&str> {
    let op = v["op"].as_str().context("missing op")?;
    Ok(match op {
        "queue" if v["guard"] == "off" => "guard_off",
        "queue" if v["allow"] == true => "allow",
        _ => op,
    })
}

/// Operations that let an upload past the ransomware guard. Only these work
/// without approval where nobody could be asked: a server would otherwise
/// stay without backups.
fn releases(op: &str) -> bool {
    matches!(op, "allow" | "guard_off")
}

const NO_SCREEN: &str = "without approval: nobody is signed in at the screen";

/// Approves letting a held upload through from the command line. Returns what
/// to add to the event log.
pub(super) fn approve_release() -> Result<String> {
    if !has_screen() {
        return Ok(format!(", {NO_SCREEN}"));
    }
    verify_user(sensitive("allow").context("unknown operation")?)?;
    Ok(String::new())
}

/// Whether this account is signed in at a screen, where it can be asked. Read
/// from the system, not from variables such as `DISPLAY`, which the program
/// that asks could clear.
#[cfg(all(target_os = "linux", not(test)))]
fn has_screen() -> bool {
    let ask = |args: &[&str]| {
        crate::child::command("/usr/bin/loginctl")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() }.to_string();
    // No answer: this account has no session, or the system has no logind.
    let Some(ids) = ask(&["show-user", &uid, "--property=Sessions", "--value"]) else {
        return ["DISPLAY", "WAYLAND_DISPLAY"]
            .iter()
            .any(|v| std::env::var_os(v).is_some());
    };
    ids.split_whitespace()
        .any(|id| ask(&["show-session", id, "--property=Type"]).is_none_or(|kind| graphical(&kind)))
}

#[cfg(any(target_os = "linux", test))]
fn graphical(session: &str) -> bool {
    ["Type=x11", "Type=wayland", "Type=mir"].contains(&session.trim())
}

/// The console belongs to whoever is signed in at the screen.
#[cfg(all(target_os = "macos", not(test)))]
fn has_screen() -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    fs::metadata("/dev/console").is_ok_and(|m| m.uid() == uid)
}

/// Windows always has a desktop to ask at.
#[cfg(all(not(any(target_os = "linux", target_os = "macos")), not(test)))]
fn has_screen() -> bool {
    true
}

#[cfg(test)]
thread_local! {
    /// Whether the person approves, and whether there is a screen to ask at.
    pub(super) static PERSON: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((true, true)) };
}
#[cfg(test)]
fn has_screen() -> bool {
    PERSON.get().1
}
#[cfg(test)]
pub(super) fn verify_user(action: &str) -> Result<()> {
    ensure!(PERSON.get().0, "refused to {action}");
    Ok(())
}

/// Touch ID, or the account password where Touch ID is off or unavailable,
/// through LocalAuthentication. Unlike an administrator prompt it works for
/// standard accounts. `None` when it cannot ask here (no login session, no
/// password set), so the caller can fall back to the administrator prompt.
#[cfg(all(target_os = "macos", not(test)))]
fn device_owner(reason: &str) -> Option<bool> {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSError, NSString};
    use objc2_local_authentication::{LAContext, LAError, LAPolicy};
    let policy = LAPolicy::DeviceOwnerAuthentication;
    // SAFETY: a plain constructor without arguments.
    let context = unsafe { LAContext::new() };
    // SAFETY: `context` is alive and `policy` is one of the framework's constants.
    unsafe { context.canEvaluatePolicy_error(policy) }.ok()?;
    let (send, answer) = std::sync::mpsc::channel();
    // Runs once, on a queue of the framework: only the answer crosses over.
    let reply = RcBlock::new(move |ok: Bool, error: *mut NSError| {
        // SAFETY: the framework passes null or an error that lives for this call.
        let code = unsafe { error.as_ref() }.map(|e| e.code());
        let _ = send.send((ok.as_bool(), code));
    });
    let reason = NSString::from_str(reason);
    // SAFETY: the framework copies `reply`, which owns all it uses and may run
    // on any thread; `reason` is a valid string for the whole call.
    unsafe { context.evaluatePolicy_localizedReason_reply(policy, &reason, &reply) };
    match answer.recv_timeout(std::time::Duration::from_secs(120)) {
        Ok((true, _)) => Some(true),
        Ok((false, Some(code))) if code == LAError::NotInteractive.0 => None,
        Ok(_) => Some(false),
        Err(_) => {
            // Nobody answered: close the dialog rather than leave it open.
            // SAFETY: `context` is alive; invalidating may happen at any time.
            unsafe { context.invalidate() };
            Some(false)
        }
    }
}

/// Asks the person at this computer to approve `action`, such as "export
/// the recovery kit".
#[cfg(not(test))]
pub(super) fn verify_user(action: &str) -> Result<()> {
    use std::process::Stdio;
    #[cfg(target_os = "macos")]
    if let Some(verified) = device_owner(action) {
        ensure!(
            verified,
            "Local OS authorization failed. Approve with Touch ID or your account password."
        );
        return Ok(());
    }
    #[cfg(windows)]
    let mut c = {
        use std::os::windows::process::CommandExt;
        let path = PathBuf::from(
            std::env::var_os("SystemRoot").context("Windows system directory unavailable")?,
        )
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let mut cmd = crate::child::command(path);
        cmd.creation_flags(0x08000000).args(["-NoProfile","-NonInteractive","-Command",r#"
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null=[Windows.Security.Credentials.UI.UserConsentVerifier,Windows.Security.Credentials.UI,ContentType=WindowsRuntime]
$result=[Windows.Security.Credentials.UI.UserConsentVerificationResult,Windows.Security.Credentials.UI,ContentType=WindowsRuntime]
$asTask=([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {$_.Name -eq 'AsTask' -and $_.IsGenericMethod -and $_.GetGenericArguments().Length -eq 1 -and $_.GetParameters().Length -eq 1})[0]
$available=[Windows.Security.Credentials.UI.UserConsentVerifierAvailability,Windows.Security.Credentials.UI,ContentType=WindowsRuntime]
$op=[Windows.Security.Credentials.UI.UserConsentVerifier]::CheckAvailabilityAsync()
$task=$asTask.MakeGenericMethod($available).Invoke($null,@($op))
if (-not $task.Wait(15000)) {exit 1}
if ($task.Result.ToString() -in 'DeviceNotPresent','NotConfiguredForUser','DisabledByPolicy') {exit 3}
$op=[Windows.Security.Credentials.UI.UserConsentVerifier]::RequestVerificationAsync($env:JT_REASON)
$task=$asTask.MakeGenericMethod($result).Invoke($null,@($op))
if ($task.Wait(90000) -and $task.Result.ToString() -eq 'Verified') {exit 0}
exit 1"#]);
        cmd
    };
    // Where LocalAuthentication cannot ask: an administrator's password.
    #[cfg(target_os = "macos")]
    let mut c = {
        let mut cmd = crate::child::command("/usr/bin/osascript");
        cmd.args(["-e",r#"do shell script "/usr/bin/true" with administrator privileges with prompt (system attribute "JT_REASON")"#]);
        cmd
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut c = {
        let mut cmd = crate::child::command("/usr/bin/pkcheck");
        cmd.args([
            "--action-id",
            "org.jalantol.sensitive",
            "--process",
            &std::process::id().to_string(),
            "--allow-user-interaction",
        ]);
        cmd
    };
    let reason = format!("Jalantol wants to {action}.");
    // An environment variable, so the text is never parsed as script.
    let status = c
        .env("JT_REASON", &reason)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    // Windows Hello is not set up, so it cannot ask: the account password.
    #[cfg(windows)]
    if status.as_ref().is_ok_and(|s| s.code() == Some(3)) {
        return windows_password::ask(&reason);
    }
    ensure!(
        status.is_ok_and(|s| s.success()),
        "Local OS authorization failed or unavailable. Check Windows Hello, macOS authentication or the Jalantol polkit policy."
    );
    Ok(())
}

#[cfg(test)]
mod prompt_tests {
    use super::sensitive;

    #[test]
    fn sensitive_actions_say_what_is_approved() {
        for op in [
            "kit",
            "revoke",
            "settings",
            "baper_pair",
            "apply_cleanup",
            "allow",
            "guard_off",
        ] {
            let action = sensitive(op).unwrap();
            // Read as "Jalantol wants to {action}."
            assert!(action.starts_with(|c: char| c.is_ascii_lowercase()), "{op}");
            assert!(!action.ends_with('.'), "{op}");
        }
        for op in ["browse", "status", "restore", "audit"] {
            assert!(sensitive(op).is_none(), "{op}");
        }
    }

    #[test]
    fn only_a_session_at_a_screen_can_be_asked() {
        assert!(super::graphical("Type=wayland\n") && super::graphical("Type=x11"));
        assert!(!super::graphical("Type=tty\n") && !super::graphical(""));
    }
}
