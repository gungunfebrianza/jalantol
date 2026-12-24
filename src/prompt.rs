//! Reads a secret from the terminal without showing it.
//!
//! When standard input is not a console (a pipe or a file), there is nothing
//! to hide and the line is read as is.

use std::io;

fn read_line() -> io::Result<String> {
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line)
}

#[cfg(windows)]
pub fn hidden() -> io::Result<String> {
    use windows_sys::Win32::System::Console::{
        CONSOLE_MODE, ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE,
        SetConsoleMode,
    };
    // SAFETY: plain console calls on this process's own input handle.
    let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    let mut mode: CONSOLE_MODE = 0;
    // SAFETY: `mode` is a valid out pointer for the duration of the call.
    let console = unsafe { GetConsoleMode(handle, &mut mode) } != 0;
    if console {
        // SAFETY: as above; echo is restored below whatever the read returns.
        unsafe { SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) };
    }
    let line = read_line();
    if console {
        // SAFETY: restores the mode read above.
        unsafe { SetConsoleMode(handle, mode) };
    }
    // The Enter key was not echoed (or there was no console): end the prompt line.
    eprintln!();
    line
}

#[cfg(unix)]
pub fn hidden() -> io::Result<String> {
    use std::sync::OnceLock;
    // The terminal settings to put back if Ctrl+C ends the program mid-prompt.
    static SAVED: OnceLock<libc::termios> = OnceLock::new();
    extern "C" fn interrupted(signal: libc::c_int) {
        if let Some(saved) = SAVED.get() {
            // SAFETY: tcsetattr, signal and raise are async-signal-safe.
            unsafe {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, saved);
                libc::signal(signal, libc::SIG_DFL);
                libc::raise(signal);
            }
        }
    }
    // SAFETY: termios is plain data, filled in by tcgetattr.
    let mut saved: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: valid file descriptor and out pointer.
    let tty = unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut saved) } == 0;
    if !tty {
        let line = read_line();
        eprintln!();
        return line;
    }
    let saved = *SAVED.get_or_init(|| saved);
    let mut quiet = saved;
    quiet.c_lflag &= !libc::ECHO;
    // SAFETY: installs a handler that only restores the terminal, then
    // re-raises the signal with its default action.
    let previous = unsafe {
        libc::signal(
            libc::SIGINT,
            interrupted as extern "C" fn(libc::c_int) as libc::sighandler_t,
        )
    };
    // SAFETY: valid descriptor and settings derived from the current ones.
    unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &quiet) };
    let line = read_line();
    // SAFETY: restores what tcgetattr returned and the previous handler.
    unsafe {
        libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &saved);
        libc::signal(libc::SIGINT, previous);
    }
    eprintln!();
    line
}
