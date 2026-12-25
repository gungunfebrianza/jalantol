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
        if !matches!(
            op,
            "baper_pair"
                | "baper_stop"
                | "baper_dashboard"
                | "baper_restore"
                | "baper_cleanup"
                | "archive_local"
                | "apply_cleanup"
                | "apply_retention"
                | "kit"
                | "revoke"
                | "permissions"
                | "reconnect"
                | "settings"
                | "repair"
        ) {
            return Ok(());
        }
        let _guard = self
            .runtime
            .auth_prompt
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Another authentication request is pending"))?;
        let verified = verify_user();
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

#[cfg(test)]
pub(super) fn verify_user() -> Result<()> {
    Ok(())
}

#[cfg(not(test))]
pub(super) fn verify_user() -> Result<()> {
    use std::process::Stdio;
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
$op=[Windows.Security.Credentials.UI.UserConsentVerifier]::RequestVerificationAsync('Approve this Jalantol action')
$task=$asTask.MakeGenericMethod($result).Invoke($null,@($op))
if ($task.Wait(90000) -and $task.Result.ToString() -eq 'Verified') {exit 0}
exit 1"#]);
        cmd
    };
    #[cfg(target_os = "macos")]
    let mut c = {
        let mut cmd = crate::child::command("/usr/bin/osascript");
        cmd.args(["-e",r#"do shell script "/usr/bin/true" with administrator privileges with prompt "Authorize Jalantol""#]);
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
    ensure!(
        c.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success()),
        "Local OS authorization failed or unavailable. Check Windows Hello, macOS authentication or the Jalantol polkit policy."
    );
    Ok(())
}
