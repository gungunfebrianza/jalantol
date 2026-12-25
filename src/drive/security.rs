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
        _ => return None,
    })
}

#[cfg(test)]
pub(super) fn verify_user(_action: &str) -> Result<()> {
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
    let context = unsafe { LAContext::new() };
    unsafe { context.canEvaluatePolicy_error(policy) }.ok()?;
    let (send, answer) = std::sync::mpsc::channel();
    // Runs once, on a queue of the framework: only the answer crosses over.
    let reply = RcBlock::new(move |ok: Bool, error: *mut NSError| {
        let code = unsafe { error.as_ref() }.map(|e| e.code());
        let _ = send.send((ok.as_bool(), code));
    });
    let reason = NSString::from_str(reason);
    unsafe { context.evaluatePolicy_localizedReason_reply(policy, &reason, &reply) };
    match answer.recv_timeout(std::time::Duration::from_secs(120)) {
        Ok((true, _)) => Some(true),
        Ok((false, Some(code))) if code == LAError::NotInteractive.0 => None,
        Ok(_) => Some(false),
        Err(_) => {
            // Nobody answered: close the dialog rather than leave it open.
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
    // An environment variable, so the text is never parsed as script.
    ensure!(
        c.env("JT_REASON", format!("Jalantol wants to {action}."))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success()),
        "Local OS authorization failed or unavailable. Check Windows Hello, macOS authentication or the Jalantol polkit policy."
    );
    Ok(())
}

#[cfg(test)]
mod prompt_tests {
    use super::sensitive;

    #[test]
    fn sensitive_actions_say_what_is_approved() {
        for op in ["kit", "revoke", "settings", "baper_pair", "apply_cleanup"] {
            let action = sensitive(op).unwrap();
            // Read as "Jalantol wants to {action}."
            assert!(action.starts_with(|c: char| c.is_ascii_lowercase()), "{op}");
            assert!(!action.ends_with('.'), "{op}");
        }
        for op in ["browse", "status", "restore", "audit"] {
            assert!(sensitive(op).is_none(), "{op}");
        }
    }
}
