//! Bounded watcher coalescing and per-agent transfer feedback.
use super::*;
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

#[derive(Default)]
pub(super) struct Tuning {
    pub low_memory: bool,
    pub backoff: u64,
    streak: u8,
}
impl Tuning {
    pub fn report(&mut self, stalled: bool) {
        if stalled {
            self.backoff = (self.backoff + 1).min(3);
            self.streak = 0;
        } else {
            self.streak += 1;
            if self.streak >= 8 {
                self.backoff = self.backoff.saturating_sub(1);
                self.streak = 0;
            }
        }
    }
}

/// One shared request-width controller for every upload worker.
///
/// Additive increase while PUTs finish under the target time, multiplicative
/// decrease on a slow, partial, failed or throttled request. This settles at the
/// largest width the link sustains instead of oscillating around a threshold.
pub(super) struct Aimd {
    window: f64,
}
impl Default for Aimd {
    fn default() -> Self {
        Self { window: 1.0 }
    }
}
impl Aimd {
    /// Target duration for one PUT. Faster grows the window, slower shrinks it.
    pub const FAST: Duration = Duration::from_secs(5);
    pub const SLOW: Duration = Duration::from_secs(8);
    pub fn width(&self, max: u64) -> u64 {
        (self.window.floor() as u64).clamp(1, max.max(1))
    }
    pub fn success(&mut self, elapsed: Duration, max: u64) {
        if elapsed < Self::FAST {
            self.window = (self.window + 1.0 / self.window.max(1.0)).min(max.max(1) as f64);
        } else if elapsed > Self::SLOW {
            self.window = (self.window / 2.0).max(1.0);
        }
    }
    pub fn congested(&mut self) {
        self.window = (self.window / 2.0).max(1.0);
    }
}

#[derive(Default)]
pub(super) struct Changes {
    pub paths: BTreeSet<String>,
    pub full: bool,
}
impl Changes {
    pub fn add(&mut self, path: Option<String>) {
        if self.full {
            return;
        }
        if let Some(path) = path
            && self.paths.len() < 2048
        {
            self.paths.insert(path);
        } else {
            self.paths.clear();
            self.full = true;
        }
    }
}

impl Hub {
    pub(super) fn memory_sample(&self) {
        let mut sys = sysinfo::System::new();
        sys.refresh_memory();
        let free = sys.available_memory();
        self.runtime.tuning.lock().unwrap().low_memory =
            free > 0 && (free < 512 * 1024 * 1024 || free < sys.total_memory() / 10);
    }
    // One signal controls reader slots, request size, pacing and future worker admission.
    pub(super) fn limits(&self, p: &Prefs) -> (usize, u64, u64) {
        let t = self.runtime.tuning.lock().unwrap();
        let level = if !p.adaptive {
            0
        } else if t.low_memory || self.runtime.congestion.load(Ordering::Relaxed) > now() {
            3
        } else {
            t.backoff
        };
        let speed = if p.quiet { p.speed.min(2) } else { p.speed };
        (
            (p.workers >> level).max(1),
            (8u64 >> level).min((p.temp_mb / 64).max(1)),
            (speed >> level).max(1),
        )
    }
    pub(super) fn wake_changes(&self, changes: Changes) -> Result<()> {
        let db = self.db();
        let schedules = db
            .prepare("SELECT id,source,dest FROM schedules WHERE rule='watch'")?
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut pending = self.runtime.dirty.lock().unwrap();
        for (id, source, dest) in schedules {
            let prefix = format!("{source}/");
            let mut found = false;
            if changes.full {
                pending
                    .entry((source.clone(), dest.clone()))
                    .or_default()
                    .add(None);
                found = true;
            } else {
                for path in &changes.paths {
                    if source.is_empty()
                        || path == &source
                        || path.starts_with(&prefix)
                        || source.starts_with(&format!("{path}/"))
                    {
                        pending
                            .entry((source.clone(), dest.clone()))
                            .or_default()
                            .add(Some(path.clone()));
                        found = true;
                    }
                }
            }
            if found {
                db.execute(
                    "UPDATE schedules SET next=min(next,?) WHERE id=?",
                    params![now() + 2, id],
                )?;
            }
        }
        Ok(())
    }
    pub(super) fn delta(
        &self,
        source: &str,
        dest: &str,
        p: &Prefs,
    ) -> Result<Option<(i64, BTreeSet<String>)>> {
        let dirty = self
            .runtime
            .dirty
            .lock()
            .unwrap()
            .remove(&(source.into(), dest.into()));
        let Some(d) = dirty else { return Ok(None) };
        if d.full || d.paths.is_empty() || source.starts_with("Baper-") {
            return Ok(None);
        }
        // Directory moves, removals, ignored paths and shard changes need a complete walk.
        for path in &d.paths {
            if crate::files::validate(path).is_err()
                || queue::ignored(path)
                || path.contains("-of-")
                || p.excludes.iter().any(|x| !x.is_empty() && path.contains(x))
                || !crate::files::resolve(&self.root, path).is_ok_and(|file| file.is_file())
            {
                return Ok(None);
            }
        }
        let base=self.db().query_row("SELECT id FROM ready_snapshots WHERE id=(SELECT max(id) FROM snapshots WHERE source=? AND dest=?)",params![source,dest],|r|r.get(0)).optional()?;
        Ok(base.map(|id| (id, d.paths)))
    }
}
