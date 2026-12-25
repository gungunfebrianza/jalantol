//! Keeping a sharing computer awake, so other devices can reach it. Plugged
//! in, a share keeps it awake the whole time; on battery, only while someone
//! uses the share and for a few minutes after, so a share left running (as a
//! service, say) does not drain a laptop. The display may sleep either way,
//! and closing a laptop's lid still puts it to sleep.

use std::{
    sync::atomic::{AtomicU64, Ordering},
    sync::mpsc,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// When the share last answered a request, in seconds since 1970.
static LAST_USE: AtomicU64 = AtomicU64::new(0);
/// How long after the last request a share on battery keeps the computer awake.
pub const LINGER: Duration = Duration::from_secs(5 * 60);
/// How often the keeper looks again; shorter than any idle-sleep timer.
const TICK: Duration = Duration::from_secs(30);

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Counts as use of the share: the server calls it for every request.
pub fn touch() {
    LAST_USE.store(now(), Ordering::Relaxed);
}

fn in_use() -> bool {
    now().saturating_sub(LAST_USE.load(Ordering::Relaxed)) < LINGER.as_secs()
}

/// Keeps the computer awake as described above until dropped.
pub struct Awake {
    stop: Option<mpsc::Sender<()>>,
    keeper: Option<thread::JoinHandle<()>>,
}

impl Drop for Awake {
    fn drop(&mut self) {
        // Closing the channel wakes the keeper at once.
        self.stop.take();
        if let Some(keeper) = self.keeper.take() {
            let _ = keeper.join();
        }
    }
}

/// Starts keeping the computer awake; starting counts as use, so a share
/// begun on battery stays reachable for its first minutes too.
pub fn start() -> Awake {
    touch();
    let (stop, stopped) = mpsc::channel::<()>();
    let keeper = thread::Builder::new()
        .name("keep-awake".into())
        .spawn(move || {
            // Holds child processes on macOS and Linux; nothing on Windows.
            #[allow(clippy::default_constructed_unit_structs)]
            let mut keep = Keeper::default();
            loop {
                keep.tick(in_use());
                match stopped.recv_timeout(TICK) {
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    _ => break,
                }
            }
        })
        .ok();
    Awake {
        stop: Some(stop),
        keeper,
    }
}

/// macOS: `caffeinate -s` holds the computer awake on AC power for the whole
/// share; while the share is in use, short `caffeinate -i` runs keep it awake
/// on battery too. Each watches this process (`-w`), so none outlives it.
#[cfg(target_os = "macos")]
#[derive(Default)]
struct Keeper {
    plugged: Option<std::process::Child>,
    busy: Option<std::process::Child>,
}

#[cfg(target_os = "macos")]
impl Keeper {
    fn caffeinate(args: &[&str]) -> Option<std::process::Child> {
        use std::process::Stdio;
        let pid = std::process::id().to_string();
        crate::child::command("/usr/bin/caffeinate")
            .args(args)
            .args(["-w", &pid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
    }

    fn tick(&mut self, in_use: bool) {
        if self.plugged.is_none() {
            self.plugged = Self::caffeinate(&["-s"]);
        }
        let running = self
            .busy
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if in_use && !running {
            // Longer than a tick, so the next one takes over without a gap.
            let seconds = (TICK.as_secs() * 2).to_string();
            self.busy = Self::caffeinate(&["-i", "-t", &seconds]);
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for Keeper {
    fn drop(&mut self) {
        for child in [self.plugged.as_mut(), self.busy.as_mut()]
            .into_iter()
            .flatten()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Windows: each tick on AC power, or while the share is in use, resets the
/// idle-sleep timer once (`ES_SYSTEM_REQUIRED` without `ES_CONTINUOUS`), so
/// nothing is left to undo when the share stops.
#[cfg(windows)]
#[derive(Default)]
struct Keeper;

#[cfg(windows)]
impl Keeper {
    fn plugged_in() -> bool {
        use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        // SAFETY: GetSystemPowerStatus fills the zeroed struct it is given.
        let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
            return true;
        }
        // 0 is on battery; 1 is plugged in, 255 unknown (a desktop PC).
        status.ACLineStatus != 0
    }

    fn tick(&mut self, in_use: bool) {
        use windows_sys::Win32::System::Power::{ES_SYSTEM_REQUIRED, SetThreadExecutionState};
        if in_use || Self::plugged_in() {
            // SAFETY: a plain Win32 call with a constant flag.
            unsafe { SetThreadExecutionState(ES_SYSTEM_REQUIRED) };
        }
    }
}

/// Linux: a short `systemd-inhibit` (idle and sleep) each tick while plugged
/// in or in use, as the desktop app holds one. Without systemd, nothing. A
/// machine with no battery (a DGX Spark, a desktop) counts as plugged in.
#[cfg(not(any(target_os = "macos", windows)))]
#[derive(Default)]
struct Keeper(Option<std::process::Child>);

#[cfg(not(any(target_os = "macos", windows)))]
impl Keeper {
    fn plugged_in() -> bool {
        let Ok(supplies) = std::fs::read_dir("/sys/class/power_supply") else {
            return true;
        };
        let read = |dir: &std::path::Path, name: &str| {
            std::fs::read_to_string(dir.join(name))
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        let (mut battery, mut mains) = (false, false);
        for supply in supplies.flatten() {
            let dir = supply.path();
            match read(&dir, "type").as_str() {
                "Battery" => battery = true,
                "Mains" | "USB" if read(&dir, "online") == "1" => mains = true,
                _ => {}
            }
        }
        mains || !battery
    }

    fn tick(&mut self, in_use: bool) {
        use std::process::Stdio;
        let running = self
            .0
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if running || !(in_use || Self::plugged_in()) {
            return;
        }
        // Longer than a tick, so the next one takes over without a gap.
        let seconds = (TICK.as_secs() * 2).to_string();
        self.0 = crate::child::command("systemd-inhibit")
            .args([
                "--what=sleep:idle",
                "--who=Jalantol",
                "--why=Sharing a folder",
                "--mode=block",
                "sleep",
                &seconds,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
impl Drop for Keeper {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn use_lasts_a_few_minutes() {
        LAST_USE.store(now() - LINGER.as_secs() - 1, Ordering::Relaxed);
        assert!(!in_use());
        touch();
        assert!(in_use());
    }
}
