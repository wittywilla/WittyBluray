// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A disc's code cannot be trusted to stop. Java's own limits cover its heap; these are the ones it
//! cannot see or reach (native memory, threads, processor time), watched from this side of the pipe,
//! where disc code has no way to interfere. Past any of them the process is ended and the disc plays
//! from its playlists, as it would have without Java.
//!
//! The numbers come from `/proc` on Linux and `ps` on the BSDs. On Windows and macOS they come from
//! the system's own calls: starting a program every second for each disc would cost more than
//! the watch it serves, and in a module's box `ps` can't start at all.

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
    /// Bytes in the disc's storage and temporary area; 0 = no limit.
    pub disk: u64,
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
        Limits {
            memory: 768 << 20,
            threads: 512,
            disk: 72 << 20,
            cores: n.min(2.0) * 0.9,
            window: Duration::from_secs(60),
            every: Duration::from_secs(1),
        }
    }
}

impl Limits {
    /// Leaves a process to Java's own limits (the process is looked at once an hour).
    pub fn none() -> Self {
        Limits { memory: 0, threads: 0, disk: 0, cores: 0.0, window: Duration::ZERO, every: Duration::from_secs(3600) }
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
    #[cfg(target_os = "macos")]
    {
        usage_macos(pid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        usage_ps(pid)
    }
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
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn usage_ps(pid: u32) -> Option<ProcUsage> {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-o", "time=", "-p", &pid.to_string()]).output().ok()?;
    let mut u = parse_ps(&String::from_utf8_lossy(&out.stdout))?;
    u.threads = threads_ps(pid);
    Some(u)
}

/// Parses `ps -o rss= -o time=`: kilobytes, then `[dd-]hh:mm:ss[.cc]` or `mm:ss.cc`.
#[cfg_attr(any(target_os = "linux", target_os = "macos", windows), allow(dead_code))] // Linux, macOS and Windows read the numbers otherwise; the tests run it everywhere.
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

/// Counts a process's threads with `ps`, which lists one line for each on FreeBSD with `-H`. Without it the thread limit would never apply there. 0 when
/// `ps` can't say.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn threads_ps(pid: u32) -> usize {
    if !cfg!(any(target_os = "freebsd", target_os = "dragonfly")) {
        return 0;
    }
    let Ok(out) = std::process::Command::new("ps").args(["-H", "-o", "lwp=", "-p", &pid.to_string()]).output() else { return 0 };
    count_lines(&String::from_utf8_lossy(&out.stdout), 0)
}

/// The non-blank lines of a listing, less its heading.
#[cfg_attr(any(target_os = "linux", target_os = "macos", windows), allow(dead_code))] // Linux, macOS and Windows read the numbers otherwise; the tests run it everywhere.
pub(crate) fn count_lines(s: &str, heading: usize) -> usize {
    s.lines().filter(|l| !l.trim().is_empty()).count().saturating_sub(heading)
}

/// Asks macOS itself.
#[cfg(target_os = "macos")]
#[allow(unsafe_code, deprecated)] // the clock's unit is said by a call libc would rather have in another crate
fn usage_macos(pid: u32) -> Option<ProcUsage> {
    let pid = i32::try_from(pid).ok()?;
    let size = i32::try_from(size_of::<libc::proc_taskinfo>()).ok()?;
    // SAFETY: both structures are plain numbers, for which all-zero is valid; each call gets one of the size it is told.
    let (t, unit) = unsafe {
        let mut t: libc::proc_taskinfo = std::mem::zeroed();
        if libc::proc_pidinfo(pid, libc::PROC_PIDTASKINFO, 0, (&raw mut t).cast(), size) != size {
            return None;
        }
        let mut unit: libc::mach_timebase_info = std::mem::zeroed();
        if libc::mach_timebase_info(&mut unit) != 0 || unit.denom == 0 {
            return None;
        }
        (t, unit)
    };
    let ticks = u128::from(t.pti_total_user) + u128::from(t.pti_total_system);
    let nanos = ticks * u128::from(unit.numer) / u128::from(unit.denom);
    Some(ProcUsage {
        memory: t.pti_resident_size,
        cpu: Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX)),
        threads: usize::try_from(t.pti_threadnum).unwrap_or(0),
    })
}

/// Asks Windows itself: committed memory (not just what is in RAM, so a disc can't get round the
/// limit by having its allocations paged out), processor time, and threads from a process snapshot.
#[cfg(windows)]
#[allow(unsafe_code)]
fn usage_windows(pid: u32) -> Option<ProcUsage> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let ft = |f: FILETIME| Duration::from_nanos(((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)) * 100);
    let mut u = ProcUsage::default();
    // SAFETY: each call gets a handle it checks, structures sized as the calls ask, and each handle
    // is closed on every path.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut m: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        m.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if K32GetProcessMemoryInfo(h, &mut m, m.cb) != 0 {
            u.memory = (m.WorkingSetSize as u64).max(m.PagefileUsage as u64);
        }
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        if GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user) != 0 {
            u.cpu = ft(kernel) + ft(user);
        }
        CloseHandle(h);
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap != INVALID_HANDLE_VALUE {
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut e) != 0;
            while ok {
                if e.th32ProcessID == pid {
                    u.threads = e.cntThreads as usize;
                    break;
                }
                ok = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
        }
    }
    Some(u)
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
