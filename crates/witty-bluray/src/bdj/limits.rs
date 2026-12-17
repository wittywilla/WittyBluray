// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A disc's code cannot be trusted to stop. Java's own limits cover its heap; these are the ones it
//! cannot see or reach (native memory, threads, processor time), watched from this side of the pipe,
//! where disc code has no way to interfere. Past any of them the process is ended and the disc plays
//! from its playlists, as it would have without Java.
//!
//! The numbers are read without `unsafe`: `/proc` on Linux, `ps` on macOS and the BSDs, and on
//! Windows one `powershell` question (std can say nothing about another process); see
//! docs/port-map/bdj.md.

use std::time::Duration;

/// What one disc's process may use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// All of it, native memory included; 0 = no limit.
    pub memory: u64,
    /// Threads; a real disc's applications need a few dozen. 0 = no limit.
    pub threads: usize,
    /// Processor cores in constant use, over `window`; 0 = no limit.
    pub cores: f64,
    /// How long `cores` must last before it counts.
    pub window: Duration,
    /// How often the process is looked at; zero or less means never.
    pub every: Duration,
}

impl Default for Limits {
    /// Leaves room for any real disc's menus. A menu that busy-waits on one core is tolerated at
    /// its low priority; many cores at once for a minute is not a menu.
    fn default() -> Self {
        let n = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        Limits { memory: 768 << 20, threads: 512, cores: n.min(2.0) * 0.9, window: Duration::from_secs(60), every: Duration::from_secs(1) }
    }
}

impl Limits {
    /// Leaves a process to Java's own limits (the process is looked at once an hour).
    pub fn none() -> Self {
        Limits { memory: 0, threads: 0, cores: 0.0, window: Duration::ZERO, every: Duration::from_secs(3600) }
    }
}

/// What a process holds now and the processor time it has had.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProcUsage {
    /// Bytes held.
    pub memory: u64,
    /// Processor time used so far.
    pub cpu: Duration,
    /// Threads.
    pub threads: usize,
}

/// Reads what the process holds and has used; `None` where that cannot be read.
pub(crate) fn usage(pid: u32) -> Option<ProcUsage> {
    #[cfg(target_os = "linux")]
    {
        usage_proc(pid)
    }
    #[cfg(windows)]
    {
        usage_windows(pid)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        usage_ps(pid)
    }
}

/// How often the process is looked at: Windows has no cheap way, so each look costs a program start.
pub(crate) fn sampling(every: Duration) -> Duration {
    if cfg!(windows) { every.max(Duration::from_secs(5)) } else { every }
}

/// The processor time and thread count of `/proc/<pid>/stat`, the resident memory of its `status`.
#[cfg(target_os = "linux")]
fn usage_proc(pid: u32) -> Option<ProcUsage> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    parse_proc(&stat, &status)
}

/// Parses `/proc/<pid>/stat` and `/proc/<pid>/status`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn parse_proc(stat: &str, status: &str) -> Option<ProcUsage> {
    // The second field is the program's name, in parentheses, and may hold spaces.
    let rest = &stat[stat.rfind(')')? + 1..];
    let w: Vec<&str> = rest.split_whitespace().collect();
    if w.len() < 22 {
        return None;
    }
    let field = |n: usize| w[n - 3].parse::<u64>().unwrap_or(0); // numbered as proc(5) numbers them
    const TICK_MS: u64 = 10; // USER_HZ is 100 on every Linux this runs on
    let cpu = Duration::from_millis((field(14) + field(15)) * TICK_MS);
    let mut u = ProcUsage { cpu, threads: field(20) as usize, memory: 0 };
    for l in status.lines() {
        if let Some(v) = l.strip_prefix("VmRSS:") {
            let kb: u64 = v.trim().trim_end_matches("kB").trim().parse().ok()?;
            u.memory = kb * 1024;
        }
    }
    Some(u)
}

/// Asks `ps`, for systems without a `/proc` to read. The thread count is a second question
/// ([`threads_ps`]), and stays 0 where `ps` has no way to say.
#[cfg(not(any(target_os = "linux", windows)))]
fn usage_ps(pid: u32) -> Option<ProcUsage> {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-o", "time=", "-p", &pid.to_string()]).output().ok()?;
    let mut u = parse_ps(&String::from_utf8_lossy(&out.stdout))?;
    u.threads = threads_ps(pid);
    Some(u)
}

/// Parses `ps -o rss= -o time=`: kilobytes, then `[dd-]hh:mm:ss[.cc]` or `mm:ss.cc`.
#[cfg_attr(any(target_os = "linux", windows), allow(dead_code))] // Linux and Windows read the numbers otherwise; the tests run it everywhere.
pub(crate) fn parse_ps(out: &str) -> Option<ProcUsage> {
    let w: Vec<&str> = out.split_whitespace().collect();
    if w.len() != 2 {
        return None;
    }
    let kb: u64 = w[0].parse().ok()?;
    let mut t = w[1];
    let mut days = 0.0;
    if let Some((d, rest)) = t.split_once('-') {
        days = d.parse::<f64>().unwrap_or(0.0);
        t = rest;
    }
    let secs = t.split(':').fold(0.0, |acc, p| acc * 60.0 + p.parse::<f64>().unwrap_or(0.0));
    Some(ProcUsage { memory: kb * 1024, cpu: Duration::from_secs_f64((days * 86400.0 + secs).max(0.0)), threads: 0 })
}

/// Counts a process's threads with `ps`, which lists one line for each: on a Mac with `-M`, under a
/// heading, and on FreeBSD with `-H`. Without it the thread limit would never apply there. 0 when
/// `ps` can't say.
#[cfg(not(any(target_os = "linux", windows)))]
fn threads_ps(pid: u32) -> usize {
    let (args, heading): (Vec<String>, usize) = if cfg!(target_os = "macos") {
        (vec!["-M".into(), "-p".into(), pid.to_string()], 1)
    } else if cfg!(any(target_os = "freebsd", target_os = "dragonfly")) {
        (vec!["-H".into(), "-o".into(), "lwp=".into(), "-p".into(), pid.to_string()], 0)
    } else {
        return 0;
    };
    let Ok(out) = std::process::Command::new("ps").args(args).output() else { return 0 };
    count_lines(&String::from_utf8_lossy(&out.stdout), heading)
}

/// The non-blank lines of a listing, less its heading.
#[cfg_attr(any(target_os = "linux", windows), allow(dead_code))] // Linux and Windows read the numbers otherwise; the tests run it everywhere.
pub(crate) fn count_lines(s: &str, heading: usize) -> usize {
    s.lines().filter(|l| !l.trim().is_empty()).count().saturating_sub(heading)
}

/// One `powershell` question: private bytes, working set, processor seconds and threads.
#[cfg(windows)]
fn usage_windows(pid: u32) -> Option<ProcUsage> {
    let script = format!(
        "$p=Get-Process -Id {pid} -ErrorAction Stop; '{{0}} {{1}} {{2}} {{3}}' -f $p.PrivateMemorySize64,$p.WorkingSet64,$p.TotalProcessorTime.TotalSeconds,$p.Threads.Count"
    );
    let mut cmd = std::process::Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    super::proc::hide(&mut cmd);
    let out = cmd.output().ok()?;
    parse_windows(&String::from_utf8_lossy(&out.stdout))
}

#[cfg_attr(not(windows), allow(dead_code))]
/// Parses what the Windows question answers. Committed memory, not just what is in RAM: a disc
/// must not get round the limit by having its allocations paged out.
pub(crate) fn parse_windows(out: &str) -> Option<ProcUsage> {
    let w: Vec<&str> = out.split_whitespace().collect();
    if w.len() != 4 {
        return None;
    }
    let private: u64 = w[0].parse().ok()?;
    let working: u64 = w[1].parse().ok()?;
    let secs: f64 = w[2].replace(',', ".").parse().ok()?;
    let threads: usize = w[3].parse().ok()?;
    Some(ProcUsage { memory: private.max(working), cpu: Duration::from_secs_f64(secs.max(0.0)), threads })
}

/// What the watch has seen: a sliding record of the processor time.
#[derive(Default)]
pub(crate) struct Watch {
    hist: Vec<(std::time::Instant, Duration)>,
}

impl Watch {
    /// Takes one sample and says why the process should end, if it should.
    pub(crate) fn check(&mut self, l: &Limits, now: std::time::Instant, u: ProcUsage) -> Option<String> {
        let mut why = None;
        if l.memory > 0 && u.memory > l.memory {
            why = Some(format!("it used {} MB of memory", u.memory >> 20));
        } else if l.threads > 0 && u.threads > l.threads {
            why = Some(format!("it started {} threads", u.threads));
        }
        self.hist.push((now, u.cpu));
        while self.hist.len() > 2 && now.duration_since(self.hist[1].0) >= l.window {
            self.hist.remove(0);
        }
        let d = now.duration_since(self.hist[0].0);
        if why.is_none() && l.cores > 0.0 && d >= l.window {
            let used = u.cpu.saturating_sub(self.hist[0].1).as_secs_f64() / d.as_secs_f64();
            if used > l.cores {
                why = Some(format!("it kept {used:.1} processor cores busy for {}s", d.as_secs_f64().round()));
            }
        }
        why
    }
}
