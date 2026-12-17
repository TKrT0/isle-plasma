//! Apps that use too much: a whole core for minutes while nobody looks at them, or the
//! memory the computer is running out of. Looked at once a minute, on the wakeup the clock
//! already needs; with the CPU mostly idle that is two small files.

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::time::Instant;

/// Share of one core that counts as busy.
const BUSY: f32 = 0.9;
/// Less than `BUSY` but still this much: others are taking its share, so it neither counts
/// nor starts over.
const HELD_BACK: f32 = 0.5;
/// Checks in a row (about minutes) before saying so.
const STREAK: u8 = 5;
/// `USER_HZ`: fixed at 100 on every Linux this runs on.
const TICKS: f32 = 100.0;
const PAGE: u64 = 4096;
/// Closing one of these ends the session, or breaks it.
const PROTECTED: [&str; 14] = [
    "isle",
    "systemd",
    "(sd-pam)",
    "kwin_wayland",
    "kwin_wayland_wr",
    "Xwayland",
    "plasmashell",
    "startplasma-way",
    "ksmserver",
    "kded6",
    "dbus-broker",
    "dbus-broker-lau",
    "pipewire",
    "wireplumber",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Load {
    /// Cores.
    Cpu(f32),
    /// Bytes.
    Memory(u64),
}

/// The process to close to be rid of the load.
#[derive(Debug, Clone, PartialEq)]
pub struct Hog {
    pub pid: u32,
    /// Start time, which tells it from a later process with the same id.
    pub start: u64,
    pub name: String,
    pub load: Load,
}

/// Process ids of the open windows.
pub struct Windows {
    /// Whether each is a terminal: what runs inside is what matters, not the terminal.
    pub terminal: HashMap<u32, bool>,
    pub active: Option<u32>,
}

struct Proc {
    parent: u32,
    start: u64,
    ticks: u64,
    name: String,
}

type Procs = HashMap<u32, Proc>;

#[derive(Default)]
pub struct LoadWatch {
    /// Last check: when, ticks of the whole computer and of each process.
    last: Option<(Instant, u64)>,
    ticks: HashMap<(u32, u64), u64>,
    streak: HashMap<(u32, u64), u8>,
    memory_told: bool,
}

impl LoadWatch {
    pub fn check(&mut self, windows: &Windows) -> Vec<Hog> {
        let now = Instant::now();
        let total = read("/proc/stat").as_deref().and_then(busy_ticks);
        let secs = self.last.map(|(at, _)| (now - at).as_secs_f32());
        let used = match (total, self.last, secs) {
            (Some(t), Some((_, before)), Some(secs)) if secs > 1.0 => {
                t.saturating_sub(before) as f32 / TICKS / secs
            }
            _ => 0.0,
        };
        self.last = total.map(|t| (now, t));

        let memory = read("/proc/meminfo").as_deref().and_then(available);
        let short = memory.is_some_and(|free| free < 0.08);
        if memory.is_some_and(|free| free > 0.15) {
            self.memory_told = false;
        }

        let mut hogs = Vec::new();
        if used >= BUSY {
            let procs = processes();
            let secs = secs.unwrap_or(60.0);
            hogs.extend(self.busy(&procs, secs, windows));
        } else {
            self.ticks.clear();
            self.streak.clear();
        }
        if short && !self.memory_told {
            self.memory_told = true;
            hogs.extend(biggest(&processes(), windows, |pid| {
                // Resident minus shared, or every process of a browser counts the same pages.
                let statm = read(&format!("/proc/{pid}/statm"))?;
                let mut pages = statm.split(' ').skip(1).map(|n| n.parse::<u64>());
                Some((pages.next()?.ok()?.saturating_sub(pages.next()?.ok()?)) * PAGE)
            }));
        }
        hogs
    }

    /// Processes that just completed the streak.
    /// ponytail: each on its own, so an app spreading its load over many is missed.
    fn busy(&mut self, procs: &Procs, secs: f32, windows: &Windows) -> Vec<Hog> {
        let mut hogs = Vec::new();
        let mut streak = HashMap::new();
        for (&pid, p) in procs {
            let id = (pid, p.start);
            let Some(before) = self.ticks.get(&id) else {
                continue;
            };
            let cores = p.ticks.saturating_sub(*before) as f32 / TICKS / secs;
            let watched = windows
                .active
                .is_some_and(|w| ancestors(procs, pid).any(|a| a == w));
            if cores < HELD_BACK || watched || PROTECTED.contains(&p.name.as_str()) {
                continue;
            }
            let before = self.streak.get(&id).copied().unwrap_or(0);
            let n = before.saturating_add(u8::from(cores >= BUSY));
            streak.insert(id, n);
            if n == STREAK && before < STREAK {
                hogs.extend(hog(procs, owner(procs, pid, windows), Load::Cpu(cores)));
            }
        }
        self.streak = streak;
        self.ticks = procs
            .iter()
            .map(|(pid, p)| ((*pid, p.start), p.ticks))
            .collect();
        hogs
    }
}

fn hog(procs: &Procs, pid: u32, load: Load) -> Option<Hog> {
    let p = procs.get(&pid)?;
    Some(Hog {
        pid,
        start: p.start,
        name: p.name.clone(),
        load,
    })
}

/// The app using the most memory, counting its processes together.
fn biggest(procs: &Procs, windows: &Windows, size: impl Fn(u32) -> Option<u64>) -> Option<Hog> {
    let mut apps: HashMap<u32, u64> = HashMap::new();
    for pid in procs.keys() {
        *apps.entry(owner(procs, *pid, windows)).or_default() += size(*pid).unwrap_or(0);
    }
    let (pid, bytes) = apps
        .into_iter()
        .filter(|(pid, _)| !PROTECTED.contains(&procs[pid].name.as_str()))
        .max_by_key(|(_, bytes)| *bytes)?;
    hog(procs, pid, Load::Memory(bytes))
}

/// A process and its ancestors. Bounded: ids can be reused while `/proc` is being read.
fn ancestors(procs: &Procs, pid: u32) -> impl Iterator<Item = u32> {
    std::iter::successors(Some(pid), |p| procs.get(p).map(|p| p.parent)).take(64)
}

/// The app with a window this process belongs to; itself if it has none or runs in a terminal.
fn owner(procs: &Procs, pid: u32, windows: &Windows) -> u32 {
    match ancestors(procs, pid).find(|p| windows.terminal.contains_key(p)) {
        Some(app) if !windows.terminal[&app] && procs.contains_key(&app) => app,
        _ => pid,
    }
}

/// `SIGTERM`, if that process is still the same one.
pub fn terminate(pid: u32, start: u64) {
    if is_running(pid, start) {
        let _ = std::process::Command::new("kill")
            .arg(pid.to_string())
            .status();
    }
}

pub fn is_running(pid: u32, start: u64) -> bool {
    read(&format!("/proc/{pid}/stat"))
        .as_deref()
        .and_then(parse_stat)
        .is_some_and(|p| p.start == start)
}

/// Names are not always UTF-8.
fn read(path: &str) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The user's own processes: the others cannot be closed.
fn processes() -> Procs {
    let Ok(me) = std::fs::metadata("/proc/self").map(|m| m.uid()) else {
        return Procs::new();
    };
    let entries = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    entries
        .filter_map(|e| {
            let pid = e.file_name().to_str()?.parse().ok()?;
            (e.metadata().ok()?.uid() == me).then_some(())?;
            Some((pid, parse_stat(&read(&format!("/proc/{pid}/stat"))?)?))
        })
        .collect()
}

fn parse_stat(stat: &str) -> Option<Proc> {
    // The name is in parentheses and may contain anything, parentheses too.
    let (head, rest) = stat.rsplit_once(')')?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let number = |i: usize| fields.get(i)?.parse::<u64>().ok();
    Some(Proc {
        parent: number(1)? as u32,
        ticks: number(11)? + number(12)?,
        start: number(19)?,
        name: head.split_once('(')?.1.to_string(),
    })
}

/// Everything but idle and waiting for the disk.
fn busy_ticks(stat: &str) -> Option<u64> {
    let cpu: Vec<u64> = stat
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .filter_map(|n| n.parse().ok())
        .collect();
    let at = |i: usize| cpu.get(i).copied();
    Some(at(0)? + at(1)? + at(2)? + at(5)? + at(6)?)
}

/// Memory left, 0.0 to 1.0.
fn available(meminfo: &str) -> Option<f32> {
    let value = |key: &str| -> Option<f32> {
        let line = meminfo.lines().find(|l| l.starts_with(key))?;
        line.split_whitespace().nth(1)?.parse().ok()
    };
    Some(value("MemAvailable:")? / value("MemTotal:")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn procs(list: &[(u32, u32, &str, u64)]) -> Procs {
        list.iter()
            .map(|&(pid, parent, name, ticks)| {
                let p = Proc {
                    parent,
                    start: 7,
                    ticks,
                    name: name.into(),
                };
                (pid, p)
            })
            .collect()
    }

    fn windows(active: Option<u32>) -> Windows {
        Windows {
            terminal: HashMap::from([(10, false), (20, true)]),
            active,
        }
    }

    /// A page of the browser (10), a build in the terminal (20) and KWin, all at full speed.
    fn at_minute(n: u64) -> Procs {
        let t = n * 6000;
        procs(&[
            (1, 0, "systemd", 0),
            (5, 1, "kwin_wayland", t),
            (10, 1, "chrome", 0),
            (11, 10, "chrome", t),
            (20, 1, "kitty", 0),
            (21, 20, "fish", 0),
            (22, 21, "node", t),
            (30, 1, "idle", n * 10),
        ])
    }

    fn told(active: Option<u32>) -> Vec<(u32, u64)> {
        let mut watch = LoadWatch::default();
        let mut told = Vec::new();
        for n in 0..12 {
            let hogs = watch.busy(&at_minute(n), 60.0, &windows(active));
            told.extend(hogs.into_iter().map(|h| (h.pid, n)));
        }
        told.sort();
        told
    }

    #[test]
    fn only_lasting_load_is_told_and_once() {
        // The whole browser, but only the command inside the terminal.
        assert_eq!(told(None), [(10, 5), (22, 5)]);
        assert_eq!(told(Some(10)), [(22, 5)]);
        assert_eq!(told(Some(20)), [(10, 5)]);
    }

    #[test]
    fn a_busy_computer_does_not_reset_the_count() {
        let mut watch = LoadWatch::default();
        let (mut ticks, mut told) = (0, Vec::new());
        for (n, share) in [100, 100, 100, 60, 100, 70, 100, 60, 100, 100]
            .iter()
            .enumerate()
        {
            ticks += share * 60;
            let procs = procs(&[(30, 1, "stuck", ticks)]);
            let hogs = watch.busy(&procs, 60.0, &windows(None));
            told.extend(hogs.iter().map(|_| n));
        }
        // The first check only takes note.
        assert_eq!(told, [8]);
    }

    #[test]
    fn memory_adds_up_by_app() {
        let size = |pid| Some(if pid == 5 { 900 } else { u64::from(pid) });
        let hog = biggest(&at_minute(0), &windows(None), size).unwrap();
        assert_eq!((hog.pid, hog.load), (30, Load::Memory(30)));
        let size = |pid| Some(if pid == 30 { 15 } else { u64::from(pid) });
        let hog = biggest(&at_minute(0), &windows(None), size).unwrap();
        assert_eq!((hog.pid, hog.load), (22, Load::Memory(22)));
        let size = |pid| Some(if pid < 12 { 20 } else { 25 });
        let hog = biggest(&procs_without_kwin(), &windows(None), size).unwrap();
        assert_eq!((hog.pid, hog.load), (10, Load::Memory(40)));
    }

    fn procs_without_kwin() -> Procs {
        let mut p = at_minute(0);
        p.remove(&5);
        p
    }

    #[test]
    fn reads_proc() {
        let p = parse_stat("42 (a) b)) S 7 1 1 0 -1 0 0 0 0 0 30 12 0 0 20 0 1 0 999 0").unwrap();
        assert_eq!(
            (p.name.as_str(), p.parent, p.ticks, p.start),
            ("a) b)", 7, 42, 999)
        );
        assert_eq!(busy_ticks("cpu  1 2 3 100 50 4 5 0 0 0\ncpu0"), Some(15));
        assert_eq!(
            available("MemTotal: 1000 kB\nMemAvailable:  250 kB\n"),
            Some(0.25)
        );
        let me = processes();
        let mine = &me[&std::process::id()];
        assert!(is_running(std::process::id(), mine.start));
        assert!(!is_running(std::process::id(), mine.start + 1));
    }
}
