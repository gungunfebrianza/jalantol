//! The Windows account password, asked in Windows' own dialog, for computers
//! where Windows Hello is not set up.
// Tests never open the dialog, only check what it returns.
#![cfg_attr(test, allow(dead_code))]
use super::*;
use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCOUNT_RESTRICTION, ERROR_CANCELLED, ERROR_LOGON_FAILURE, GetLastError, HANDLE,
    },
    Security::{
        Credentials::{
            CRED_PACK_PROTECTED_CREDENTIALS, CREDUI_INFOW, CREDUIWIN_ENUMERATE_CURRENT_USER,
            CredUIPromptForWindowsCredentialsW, CredUnPackAuthenticationBufferW,
        },
        EqualSid, GetTokenInformation, LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT,
        LogonUserW, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    System::{
        Com::CoTaskMemFree,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};
use zeroize::{Zeroize, Zeroizing};

/// Few enough that typing errors here do not lock the account.
const TRIES: usize = 3;
/// A dialog answered later than this approves nothing: whoever asked has
/// given up by then.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(120);

#[derive(Debug, PartialEq)]
enum Check {
    Verified,
    Wrong,
    /// Windows signs nobody in this way without a password, and an approval
    /// that needs none would protect nothing.
    NoPassword,
    OtherAccount,
    Refused(u32),
}

/// Asks for the password of the account Jalantol runs as.
pub(super) fn ask(reason: &str) -> Result<()> {
    let started = std::time::Instant::now();
    let mut last_error = 0;
    for _ in 0..TRIES {
        let Some((user, password)) = dialog(reason, last_error)? else {
            bail!("Local OS authorization was cancelled.");
        };
        ensure!(
            started.elapsed() < PATIENCE,
            "Local OS authorization took too long. Try again."
        );
        match check(&user, &password) {
            Check::Verified => return Ok(()),
            Check::Wrong => last_error = ERROR_LOGON_FAILURE,
            Check::NoPassword => bail!(
                "Local OS authorization needs a Windows password or PIN. Add one in Settings > Accounts > Sign-in options, then try again."
            ),
            Check::OtherAccount => bail!(
                "Local OS authorization failed: sign in with the Windows account that runs Jalantol."
            ),
            Check::Refused(code) => bail!(
                "Local OS authorization failed: Windows refused the sign-in (error {code}). A Windows Hello PIN in Settings > Accounts > Sign-in options works too."
            ),
        }
    }
    bail!("Local OS authorization failed: wrong password.")
}

fn wide(text: &str) -> Zeroizing<Vec<u16>> {
    Zeroizing::new(text.encode_utf16().chain([0]).collect())
}

/// What the dialog returns, wiped before it is freed: it holds the password.
struct Answer(*mut c_void, u32);
impl Drop for Answer {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the dialog allocated this many bytes here with
            // CoTaskMemAlloc and handed them to us.
            unsafe {
                std::slice::from_raw_parts_mut(self.0.cast::<u8>(), self.1 as usize).zeroize();
                CoTaskMemFree(self.0);
            }
        }
    }
}

type Typed = (Zeroizing<Vec<u16>>, Zeroizing<Vec<u16>>);

/// Shows the dialog. `None` when the person cancels it.
fn dialog(reason: &str, last_error: u32) -> Result<Option<Typed>> {
    let (caption, message) = (wide("Jalantol"), wide(reason));
    let info = CREDUI_INFOW {
        cbSize: size_of::<CREDUI_INFOW>() as u32,
        hwndParent: std::ptr::null_mut(),
        pszMessageText: message.as_ptr(),
        pszCaptionText: caption.as_ptr(),
        hbmBanner: std::ptr::null_mut(),
    };
    let (mut package, mut answer, mut save) = (0, Answer(std::ptr::null_mut(), 0), 0);
    // SAFETY: `info` and its strings outlive the call, the outputs are valid
    // for writing, and no input credentials are passed.
    let code = unsafe {
        CredUIPromptForWindowsCredentialsW(
            &info,
            last_error,
            &mut package,
            std::ptr::null(),
            0,
            &mut answer.0,
            &mut answer.1,
            &mut save,
            CREDUIWIN_ENUMERATE_CURRENT_USER,
        )
    };
    match code {
        0 => {
            // SAFETY: on success the dialog filled in this buffer.
            let bytes =
                unsafe { std::slice::from_raw_parts(answer.0.cast::<u8>(), answer.1 as usize) };
            unpack(bytes).map(Some)
        }
        ERROR_CANCELLED => Ok(None),
        code => bail!(
            "Local OS authorization unavailable: Windows could not ask for your password (error {code}). Sign in at this computer's screen."
        ),
    }
}

/// The account name and password in a dialog's answer, both ending in a zero.
fn unpack(answer: &[u8]) -> Result<Typed> {
    let mut user = Zeroizing::new(vec![0u16; 1024]);
    let mut password = Zeroizing::new(vec![0u16; 1024]);
    let (mut users, mut passwords) = (user.len() as u32, password.len() as u32);
    // SAFETY: each length is that of its buffer, and the unused domain
    // arguments may be null.
    let ok = unsafe {
        CredUnPackAuthenticationBufferW(
            CRED_PACK_PROTECTED_CREDENTIALS,
            answer.as_ptr().cast(),
            answer.len() as u32,
            user.as_mut_ptr(),
            &mut users,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            password.as_mut_ptr(),
            &mut passwords,
        )
    };
    ensure!(
        ok != 0,
        "Local OS authorization failed: use the password of your Windows account."
    );
    Ok((user, password))
}

/// Whether this is the password of the account Jalantol runs as. Both texts
/// end in a zero.
fn check(user: &[u16], password: &[u16]) -> Check {
    if password.first().is_none_or(|c| *c == 0) {
        return Check::NoPassword;
    }
    // "COMPUTER\name" and "MicrosoftAccount\address" name the domain first.
    let (domain, name) = match user.iter().position(|c| *c == u16::from(b'\\')) {
        Some(at) => (
            Some([&user[..at], &[0]].concat()),
            user.get(at + 1..).unwrap_or_default(),
        ),
        None => (None, user),
    };
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: the texts end in a zero and `token` is valid for writing.
    let ok = unsafe {
        LogonUserW(
            name.as_ptr(),
            domain.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
            password.as_ptr(),
            LOGON32_LOGON_INTERACTIVE,
            LOGON32_PROVIDER_DEFAULT,
            &mut token,
        )
    };
    if ok == 0 {
        // SAFETY: reads this thread's last error.
        return match unsafe { GetLastError() } {
            ERROR_LOGON_FAILURE => Check::Wrong,
            ERROR_ACCOUNT_RESTRICTION => Check::NoPassword,
            code => Check::Refused(code),
        };
    }
    // SAFETY: LogonUserW succeeded, so the handle is open and ours to close.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    if runs_as(&token) {
        Check::Verified
    } else {
        Check::OtherAccount
    }
}

/// Whether the token belongs to the account of this process.
fn runs_as(token: &OwnedHandle) -> bool {
    let (Some(theirs), Some(ours)) = (account(token), own_token().and_then(|t| account(&t))) else {
        return false;
    };
    // SAFETY: each buffer starts with a TOKEN_USER whose SID lies inside it.
    unsafe {
        let sid = |b: &[u64; 32]| (*b.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        EqualSid(sid(&theirs), sid(&ours)) != 0
    }
}

fn own_token() -> Option<OwnedHandle> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `token` is valid for writing; on success the handle is ours.
    unsafe {
        (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) != 0)
            .then(|| OwnedHandle::from_raw_handle(token))
    }
}

/// The token's TOKEN_USER, boxed because its SID pointer points into it.
fn account(token: &OwnedHandle) -> Option<Box<[u64; 32]>> {
    let mut buffer = Box::new([0u64; 32]);
    let mut used = 0;
    // SAFETY: the buffer is aligned for TOKEN_USER and its size is passed.
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size_of_val(&*buffer) as u32,
            &mut used,
        )
    };
    (ok != 0).then_some(buffer)
}

#[cfg(test)]
mod password_tests {
    use super::*;
    use windows_sys::Win32::Security::Credentials::CredPackAuthenticationBufferW;

    fn pack(flags: u32, user: &str, password: &str) -> Vec<u8> {
        let (user, password) = (wide(user), wide(password));
        let mut size = 0;
        // SAFETY: the first call only asks for the size, the second writes
        // into a buffer of that size.
        unsafe {
            CredPackAuthenticationBufferW(
                flags,
                user.as_ptr(),
                password.as_ptr(),
                std::ptr::null_mut(),
                &mut size,
            );
            let mut packed = vec![0u8; size as usize];
            assert_ne!(
                CredPackAuthenticationBufferW(
                    flags,
                    user.as_ptr(),
                    password.as_ptr(),
                    packed.as_mut_ptr(),
                    &mut size,
                ),
                0
            );
            packed
        }
    }
    fn text(wide: &[u16]) -> String {
        let end = wide.iter().position(|c| *c == 0).unwrap();
        String::from_utf16(&wide[..end]).unwrap()
    }

    #[test]
    fn the_dialogs_answer_is_read_back() {
        for flags in [0, CRED_PACK_PROTECTED_CREDENTIALS] {
            let (user, password) = unpack(&pack(flags, "PC\\someone", "pässword 1")).unwrap();
            assert_eq!(text(&user), "PC\\someone");
            assert_eq!(text(&password), "pässword 1");
        }
        let e = unpack(&[1, 2, 3]).unwrap_err().to_string();
        assert!(e.contains("OS authorization"), "{e}");
    }

    // An account that does not exist, so no real one counts a failed sign-in.
    #[test]
    fn a_wrong_or_empty_password_approves_nothing() {
        for user in [".\\jalantol-no-such-user", "jalantol-no-such-user"] {
            assert_eq!(check(&wide(user), &wide("wrong")), Check::Wrong);
            assert_eq!(check(&wide(user), &wide("")), Check::NoPassword);
        }
    }

    #[test]
    fn only_the_account_that_runs_jalantol_counts() {
        assert!(runs_as(&own_token().unwrap()));
    }
}
