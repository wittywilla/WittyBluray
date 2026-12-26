// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The outer box round a disc's code, outside Java. The first box is the runtime's own list of what a disc may link
//! and touch (`tests::attack::sandbox_holds`). If that ever had a hole, or a picture or a font broke into Java itself,
//! the process it got into still reads only Java, the runtime's jar, the disc's program files and what every program
//! needs of the system; writes only in the session's temporary folder and the disc's own storage; has no network;
//! starts no program; and can't stop, read or debug another. [`outer_box`] says which of that this system has.
//!
//! - **Linux:** Landlock for files and programs, seccomp for sockets, other processes and the kernel's more exposed
//!   calls, and, where unprivileged user namespaces are allowed, a network, an IPC and a name space of its own as well.
//! - **macOS:** the system's own sandbox, with the profile `box.sb`.
//! - **Windows:** an AppContainer without capabilities and a job that holds one process (`witty-sandbox`).
//!
//! In a module, the host has put this process in a box already. Linux adds ours to it. macOS and Windows have no box
//! in a box: there Java stays in the host's. What that one holds back can't be told from inside it, and any program
//! may have started this one in a box of its own, so nothing is said to be held.
//!
//! What [`outer_box`] says is held, is: where a part of it can't be put round Java after all, Java doesn't start.
//!
//! Java dies with the server without a parent-death signal (`PR_SET_PDEATHSIG`): on Linux that fires when the
//! *thread* that started the child ends, and the module opens discs on worker threads that come and go, so
//! it would kill Java at random. The runtime ends when its stdin closes, which happens when the server goes
//! whichever way it goes, and closing a disc kills Java's whole process group.
//!
//! `unsafe` is here for what runs in the child between `fork` and `exec` (`pre_exec`): system calls only, on memory
//! made before the fork.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// What the outer box holds back on this system, whatever a disc's code does inside Java.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OuterBox {
    /// It reads and writes only the files it is given.
    pub files: bool,
    /// It has no network.
    pub network: bool,
    /// It starts no program.
    pub programs: bool,
    /// It can't stop, read or debug other programs.
    pub others: bool,
}

impl OuterBox {
    const ALL: OuterBox = OuterBox { files: true, network: true, programs: true, others: true };

    /// Whether nothing is missing.
    pub fn whole(&self) -> bool {
        *self == Self::ALL
    }

    /// What a disc's program could still do here if it got out of Java, in plain words. Empty when the box is whole.
    pub fn missing(&self) -> Vec<&'static str> {
        [
            (self.files, "read and change the files this account can"),
            (self.network, "use the network"),
            (self.programs, "start other programs"),
            (self.others, "stop other programs of this account"),
        ]
        .into_iter()
        .filter_map(|(has, words)| (!has).then_some(words))
        .collect()
    }
}

/// Which parts of the box this system has. Tried once, the first time it is asked.
pub fn outer_box() -> OuterBox {
    static IS: OnceLock<OuterBox> = OnceLock::new();
    *IS.get_or_init(sys::outer_box)
}

/// Whether this process is in somebody else's box, where Java gets none of its own.
pub(crate) fn hosted() -> bool {
    sys::hosted()
}

/// Whether what was said to be held is.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn kept(said: OuterBox, is: OuterBox) -> bool {
    (is.files || !said.files) && (is.network || !said.network) && (is.programs || !said.programs) && (is.others || !said.others)
}

/// Where Java's process may go: everything else is closed to it.
#[derive(Debug, Clone)]
pub(crate) struct Places {
    /// The runtime's jar: read.
    pub jar: PathBuf,
    /// The disc's program files: read.
    pub disc: PathBuf,
    /// The session's temporary folder: read and written.
    pub temp: PathBuf,
    /// The disc's own storage: read and written.
    pub store: PathBuf,
}

/// The one folder of a session that its Java writes: its storage and its temporary area are in it.
pub(crate) const OWN: &str = "own";

impl Places {
    /// The places of a session, or of a question to Java, whose folder is `work`.
    pub(crate) fn of(jar: PathBuf, work: &Path) -> Places {
        let own = work.join(OWN);
        Places { jar, disc: work.join("vfs"), temp: own.join("tmp"), store: own.join("store") }
    }
}

/// The folder of a Java, from its program: the one that holds `bin`, when Java's own files are in it. Else just the
/// program: a Java in `/bin` must not open the whole disk to the box.
pub(crate) fn java_home(program: &Path) -> PathBuf {
    let real = real(program);
    let home = real.parent().and_then(Path::parent).filter(|h| h.parent().is_some() && h.join("lib/modules").is_file());
    home.map_or_else(|| real.clone(), Path::to_path_buf)
}

/// The path without links, as the system's own checks see it. Windows' has a form not every program takes, so there
/// it stays.
fn real(p: &Path) -> PathBuf {
    if cfg!(windows) { p.to_path_buf() } else { std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()) }
}

/// What a crashed Java held isn't written down, and no file grows past twice what the runtime lets a disc store. Java
/// gives way to the host's other work. For the child, before `exec`.
#[cfg(unix)]
#[allow(unsafe_code)]
fn modest() -> std::io::Result<()> {
    let limits = [(libc::RLIMIT_CORE, 0), (libc::RLIMIT_FSIZE, 128 << 20)];
    for (what, most) in limits {
        let l = libc::rlimit { rlim_cur: most, rlim_max: most };
        // SAFETY: a system call on a structure on this stack.
        if unsafe { libc::setrlimit(what, &l) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    // SAFETY: a system call that takes no pointers. Failing to be nice is no reason not to start.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 5) };
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) use linux as sys;
#[cfg(target_os = "macos")]
pub(crate) use macos as sys;
#[cfg(windows)]
pub(crate) use windows as sys;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) mod sys {
    //! A system without a box: only a process group of its own, a minimal environment and the limits watched from outside.

    use super::{OuterBox, Places};
    use std::{io, path::Path, process::Command};

    pub(super) fn outer_box() -> OuterBox {
        OuterBox::default()
    }

    pub(super) fn hosted() -> bool {
        false
    }

    /// The command that starts Java.
    pub(crate) fn command(java: &Path, _: &Places) -> io::Result<Command> {
        Ok(Command::new(java))
    }
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
pub(crate) mod linux {
    use super::{OuterBox, Places, java_home, modest, real};
    use landlock::{
        ABI, Access, AccessFs, AccessNet, BitFlags, CompatLevel, Compatible, LandlockStatus, RestrictionStatus, Ruleset, RulesetAttr,
        RulesetCreated, RulesetCreatedAttr, RulesetStatus, Scope, make_bitflags, path_beneath_rules,
    };
    use seccompiler::{
        BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter, SeccompRule, TargetArch,
    };
    use std::collections::BTreeMap;
    use std::ffi::CString;
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::OnceLock;

    static ALLOWED: OnceLock<bool> = OnceLock::new();

    const FLAGS: libc::c_int = libc::CLONE_NEWUSER | libc::CLONE_NEWNET | libc::CLONE_NEWIPC | libc::CLONE_NEWUTS;

    const NEWEST: ABI = ABI::V10;
    const READ: BitFlags<AccessFs> = make_bitflags!(AccessFs::{ ReadFile | ReadDir });
    const RUN: BitFlags<AccessFs> = make_bitflags!(AccessFs::{ ReadFile | Execute });
    const USE: BitFlags<AccessFs> = make_bitflags!(AccessFs::{ ReadFile | WriteFile });

    /// What Java reads of the system besides [`LIBRARIES`]: how much memory and how many processors the machine has. Not
    /// who runs it, what the machine is called, which programs run, what is installed or where its settings are; its
    /// fonts and time zones come with it.
    const SYSTEM: [&str; 3] = ["/proc/cpuinfo", "/proc/meminfo", "/proc/stat"];
    /// The C library's parts, and what compilers count on beside it. Each file is given by itself: the folders they are
    /// in say what is installed, and some systems keep the list of it there.
    const LIBRARIES: [&str; 8] =
        ["libc.so.6", "libm.so.6", "libdl.so.2", "libpthread.so.0", "librt.so.1", "libgcc_s.so.1", "libstdc++.so.6", "libz.so.1"];
    const PLAIN: [&str; 4] = ["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom"];

    /// What the child writes into `/proc/self`: groups refused, then its own ids mapped to the server's.
    struct Maps {
        setgroups: CString,
        uid_map: CString,
        gid_map: CString,
        uid_line: Vec<u8>,
        gid_line: Vec<u8>,
    }

    impl Maps {
        fn new() -> Self {
            // SAFETY: getuid and getgid can't fail and touch no memory.
            let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
            Maps {
                setgroups: CString::new("/proc/self/setgroups").unwrap_or_default(),
                uid_map: CString::new("/proc/self/uid_map").unwrap_or_default(),
                gid_map: CString::new("/proc/self/gid_map").unwrap_or_default(),
                uid_line: format!("{uid} {uid} 1\n").into_bytes(),
                gid_line: format!("{gid} {gid} 1\n").into_bytes(),
            }
        }
    }

    /// Writes all of `data` to `path`, in the child: raw calls only.
    fn put(path: &CString, data: &[u8]) -> std::io::Result<()> {
        // SAFETY: `path` is a valid C string and `data` a live buffer, both made before the fork; open, write
        // and close are async-signal-safe.
        unsafe {
            let fd = libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let n = libc::write(fd, data.as_ptr().cast(), data.len());
            let err = std::io::Error::last_os_error();
            libc::close(fd);
            if n != data.len() as isize {
                return Err(if n < 0 { err } else { std::io::Error::from_raw_os_error(libc::EIO) });
            }
        }
        Ok(())
    }

    /// Puts the child in its namespaces, in the child, before `exec`.
    fn enter(m: &Maps) -> std::io::Result<()> {
        // SAFETY: unshare is async-signal-safe and takes no pointers.
        if unsafe { libc::unshare(FLAGS) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        put(&m.setgroups, b"deny")?;
        put(&m.uid_map, &m.uid_line)?;
        put(&m.gid_map, &m.gid_line)?;
        // The machine's name isn't told either.
        const NAMES: [&[u8]; 2] = [b"localhost", b"(none)"];
        // SAFETY: system calls on constants, with their lengths.
        let named = unsafe {
            libc::syscall(libc::SYS_sethostname, NAMES[0].as_ptr(), NAMES[0].len()) == 0
                && libc::syscall(libc::SYS_setdomainname, NAMES[1].as_ptr(), NAMES[1].len()) == 0
        };
        if named { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    }

    /// Answers `uname` in Java where it can't have a name of its own (bdj/linux/uname.rs).
    #[cfg(target_arch = "x86_64")]
    const UNAME: &[u8] = include_bytes!("../../../../bdj/linux/uname-x86_64.so");
    #[cfg(target_arch = "aarch64")]
    const UNAME: &[u8] = include_bytes!("../../../../bdj/linux/uname-aarch64.so");
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    const UNAME: &[u8] = &[];

    /// Where that lies: beside the platform's file, which Java can't write to.
    fn uname(places: &Places) -> Option<PathBuf> {
        (!UNAME.is_empty() && !namespaces()).then(|| places.jar.with_file_name("wittybluray-uname.so"))
    }

    /// Puts it there whole: another disc's Java may be reading the one before.
    fn write_uname(to: &Path) -> std::io::Result<()> {
        if std::fs::read(to).is_ok_and(|b| b == UNAME) {
            return Ok(());
        }
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let new = to.with_extension(format!("{}-{n}", std::process::id()));
        std::fs::write(&new, UNAME).and_then(|()| std::fs::rename(&new, to)).inspect_err(|_| {
            let _ = std::fs::remove_file(&new);
        })
    }

    /// What Java's environment holds for the box, once its command is made.
    pub(crate) fn environment(places: &Places) -> Option<(&'static str, PathBuf)> {
        uname(places).filter(|p| p.is_file()).map(|p| ("LD_PRELOAD", p))
    }

    /// Whether namespaces can be had. Something small is started in them once, since the settings that decide it
    /// differ between kernels and a container's seccomp profile can refuse it regardless. A program that isn't
    /// there: nothing runs, and the error says how far it got. "No such file" comes from exec, after the namespaces
    /// were made and the ids mapped; a refusal to make them comes back as a permission or argument error instead.
    pub(crate) fn namespaces() -> bool {
        *ALLOWED.get_or_init(|| {
            let mut probe = Command::new("/nonexistent/wittybluray-namespace-probe");
            probe.env_clear();
            let m = Maps::new();
            // SAFETY: the closure uses raw async-signal-safe calls on `m`, made here.
            unsafe {
                probe.pre_exec(move || enter(&m));
            }
            match probe.spawn() {
                Ok(mut c) => {
                    let _ = c.kill();
                    let _ = c.wait();
                    true
                }
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            }
        })
    }

    /// The Landlock this kernel has; 0 for none.
    fn landlock_version() -> i64 {
        const VERSION: libc::c_uint = 1;
        // SAFETY: with this flag the call takes no rules and only answers a number.
        i64::from(unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<u8>(), 0_usize, VERSION) }).max(0)
    }

    /// Our box is put round Java inside any other.
    pub(super) fn hosted() -> bool {
        false
    }

    /// Before the third a file could be emptied.
    const FILES: ABI = ABI::V3;

    pub(super) fn outer_box() -> OuterBox {
        let filter = matches!(filters(false), Ok(Some(_)));
        OuterBox { files: landlock_version() >= FILES as i64, network: filter, programs: landlock_version() >= 1, others: filter }
    }

    /// Where a system keeps its libraries.
    fn folders() -> Vec<PathBuf> {
        let folders = ["/lib", "/lib64", "/usr/lib", "/usr/lib64"].map(PathBuf::from);
        // Debian keeps them in a folder per architecture.
        let deeper = folders.each_ref().map(|f| f.join(format!("{}-linux-gnu", std::env::consts::ARCH)));
        folders.into_iter().chain(deeper).collect()
    }

    /// What starts every program that isn't whole in itself. It has to be runnable, or nothing is.
    fn loaders() -> Vec<PathBuf> {
        let starts = |n: &str| n.starts_with("ld-linux") || n.starts_with("ld-musl");
        let entries = folders().into_iter().filter_map(|f| std::fs::read_dir(f).ok()).flat_map(|e| e.flatten());
        entries.filter(|e| e.file_name().to_str().is_some_and(starts)).map(|e| e.path()).collect()
    }

    /// The files of [`LIBRARIES`] that are here.
    fn libraries() -> Vec<PathBuf> {
        folders().iter().flat_map(|f| LIBRARIES.map(|l| f.join(l))).filter(|p| p.is_file()).collect()
    }

    /// Where a test runs the system's shell in Java's place: the one library that some shells take besides.
    #[cfg(test)]
    fn shells(program: &Path) -> Vec<PathBuf> {
        if program.ends_with("java") { vec![] } else { folders().iter().map(|f| f.join("libtinfo.so.6")).filter(|p| p.is_file()).collect() }
    }

    #[cfg(not(test))]
    fn shells(_: &Path) -> Vec<PathBuf> {
        vec![]
    }

    /// What of the box the kernel says is on, once the rules are.
    fn on(s: &RestrictionStatus, filtered: bool) -> OuterBox {
        let rules = s.no_new_privs && s.ruleset != RulesetStatus::NotEnforced;
        let version = match s.landlock {
            LandlockStatus::Available { effective_abi, .. } if rules => effective_abi,
            _ => ABI::Unsupported,
        };
        OuterBox { files: version >= FILES, network: filtered, programs: version >= ABI::V1, others: filtered }
    }

    /// The rules for files and programs. With `whole`, a kernel that can't hold the files makes none.
    fn files(java: &Path, places: &Places, whole: bool) -> Result<RulesetCreated, landlock::RulesetError> {
        // It makes files and folders in its own places: no programs, links, devices or sockets.
        let write = AccessFs::from_all(NEWEST)
            & !make_bitflags!(AccessFs::{ Execute | MakeChar | MakeBlock | MakeSym | MakeSock | MakeFifo | IoctlDev });
        let home = java_home(java);
        // A distribution's Java has links to its settings in /etc.
        let settings = ["conf", "conf/security", "lib", "lib/security", "lib/jvm.cfg"].map(|p| real(&home.join(p)));
        // A path that isn't there is left out: there is nothing to reach.
        Ruleset::default()
            .set_compatibility(if whole { CompatLevel::HardRequirement } else { CompatLevel::BestEffort })
            .handle_access(AccessFs::from_all(FILES))?
            .set_compatibility(CompatLevel::BestEffort)
            .handle_access(AccessFs::from_all(NEWEST))?
            .handle_access(AccessNet::from_all(NEWEST))?
            .scope(Scope::from_all(NEWEST))?
            .create()?
            .add_rules(path_beneath_rules(SYSTEM, READ))?
            .add_rules(path_beneath_rules(libraries(), READ))?
            .add_rules(path_beneath_rules(shells(java), READ))?
            .add_rules(path_beneath_rules(PLAIN, USE))?
            .add_rules(path_beneath_rules(settings.iter().chain([&home, &places.jar, &places.disc]), READ))?
            .add_rules(path_beneath_rules([&places.temp, &places.store], write))?
            .add_rules(path_beneath_rules(loaders(), RUN))?
            .add_rules(path_beneath_rules(uname(places), READ))?
            .add_rules(path_beneath_rules([real(java)], RUN))
    }

    /// Calls a disc's Java never needs: other programs, new privileges, and the kernel's more exposed corners.
    const NEVER: &[libc::c_long] = &[
        libc::SYS_socket,
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_tkill,
        libc::SYS_rt_sigqueueinfo,
        libc::SYS_rt_tgsigqueueinfo,
        libc::SYS_pidfd_open,
        libc::SYS_pidfd_getfd,
        libc::SYS_pidfd_send_signal,
        libc::SYS_setpriority,
        libc::SYS_ioprio_set,
        libc::SYS_unshare,
        libc::SYS_setns,
        libc::SYS_mount,
        libc::SYS_umount2,
        libc::SYS_pivot_root,
        libc::SYS_chroot,
        libc::SYS_open_by_handle_at,
        libc::SYS_fchmodat,
        libc::SYS_fchmodat2,
        libc::SYS_fchown,
        libc::SYS_fchownat,
        libc::SYS_setxattr,
        libc::SYS_lsetxattr,
        libc::SYS_fsetxattr,
        463, // setxattrat, on every architecture
        libc::SYS_bpf,
        libc::SYS_perf_event_open,
        libc::SYS_userfaultfd,
        libc::SYS_keyctl,
        libc::SYS_add_key,
        libc::SYS_request_key,
        // It makes sockets with no call to see.
        libc::SYS_io_uring_setup,
        libc::SYS_io_uring_enter,
        libc::SYS_io_uring_register,
        // The older names, which newer architectures never had.
        #[cfg(target_arch = "x86_64")]
        libc::SYS_fork,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_vfork,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_chmod,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_chown,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_lchown,
    ];

    /// Stands in the filter for the process's own number, which only the child knows. No process has it: numbers end
    /// at 4 million.
    const OWN: u32 = 0x7ead_beef;

    fn is(arg: u8, op: SeccompCmpOp, value: u32) -> Result<Vec<SeccompRule>, seccompiler::BackendError> {
        Ok(vec![SeccompRule::new(vec![SeccompCondition::new(arg, SeccompCmpArgLen::Dword, op, value.into())?])?])
    }

    /// The two filters, or `None` on an architecture that has none. The second is for the one call that is answered
    /// "there is no such call", so that the C library makes its threads the older way, which the first can see.
    ///
    /// `nameless` refuses the call that says this computer's name, which Java makes as it starts and doesn't look
    /// whether it failed: something else has to answer it.
    pub(crate) fn filters(nameless: bool) -> Result<Option<[BpfProgram; 2]>, seccompiler::BackendError> {
        let Ok(arch) = TargetArch::try_from(std::env::consts::ARCH) else { return Ok(None) };
        let mut rules: BTreeMap<i64, Vec<SeccompRule>> = NEVER.iter().map(|n| (*n, vec![])).collect();
        if nameless {
            rules.insert(libc::SYS_uname, vec![]);
        }
        // Signals to itself only, as Java's own threads send each other.
        rules.insert(libc::SYS_kill, is(0, SeccompCmpOp::Ne, OWN)?);
        rules.insert(libc::SYS_tgkill, is(0, SeccompCmpOp::Ne, OWN)?);
        // Its own limits only.
        rules.insert(libc::SYS_prlimit64, is(0, SeccompCmpOp::Ne, 0)?);
        // Threads, and no processes.
        rules.insert(libc::SYS_clone, is(0, SeccompCmpOp::MaskedEq(libc::CLONE_THREAD.cast_unsigned().into()), 0)?);
        let mut newer: BTreeMap<i64, Vec<SeccompRule>> = [(libc::SYS_clone3, vec![])].into();
        // The same calls under the numbers of the x32 programs of the same processor, some of which have their own.
        #[cfg(target_arch = "x86_64")]
        {
            const X32: i64 = 0x4000_0000;
            for all in [&mut rules, &mut newer] {
                let mut same: BTreeMap<i64, Vec<SeccompRule>> = all.iter().map(|(n, r)| (n | X32, r.clone())).collect();
                all.append(&mut same);
            }
            rules.extend([521, 524, 536, 539, 540].map(|n| (n | X32, vec![])));
        }
        let refuse = SeccompAction::Errno(libc::EPERM.cast_unsigned());
        let unknown = SeccompAction::Errno(libc::ENOSYS.cast_unsigned());
        Ok(Some([
            SeccompFilter::new(rules, SeccompAction::Allow, refuse, arch)?.try_into()?,
            SeccompFilter::new(newer, SeccompAction::Allow, unknown, arch)?.try_into()?,
        ]))
    }

    /// Puts the process's own number where [`OWN`] stands. Says in how many places.
    pub(crate) fn own(filter: &mut BpfProgram, pid: u32) -> usize {
        filter.iter_mut().filter(|i| i.k == OWN).map(|i| i.k = pid).count()
    }

    /// The command that starts Java, in as much of the box as there is, and never in less than was said.
    pub(crate) fn command(java: &Path, places: &Places) -> std::io::Result<Command> {
        let mut cmd = Command::new(java);
        let maps = namespaces().then(Maps::new);
        let said = super::outer_box();
        let uname = uname(places);
        if let Some(p) = &uname {
            write_uname(p)?;
        }
        let mut files = Some(files(java, places, said.files).map_err(std::io::Error::other)?);
        let mut filters = filters(uname.is_some()).map_err(std::io::Error::other)?;
        // SAFETY: after the fork only system calls are made, on what was made before it: the rules and filters are
        // whole, and what comes back from applying them is a number or an error number.
        unsafe {
            cmd.pre_exec(move || {
                modest()?;
                if let Some(m) = &maps {
                    enter(m)?;
                }
                let bad = || std::io::Error::from_raw_os_error(libc::EPERM);
                let status = files.take().ok_or_else(bad)?.restrict_self().map_err(|_| bad())?;
                if !super::kept(said, on(&status, filters.is_some())) {
                    return Err(bad());
                }
                if let Some([first, second]) = &mut filters {
                    own(first, std::process::id());
                    seccompiler::apply_filter(second).map_err(|_| bad())?;
                    seccompiler::apply_filter(first).map_err(|_| bad())?;
                }
                Ok(())
            });
        }
        Ok(cmd)
    }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub(crate) mod macos {
    use super::{OuterBox, Places, java_home, modest, real};
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::OnceLock;

    /// The system's program that starts another in a sandbox. Apple calls it deprecated, and still ships it: its own
    /// programs use the same profiles.
    const SANDBOX: &str = "/usr/bin/sandbox-exec";
    const PROFILE: &str = include_str!("box.sb");

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Which {
        Ours,
        /// This process is in one already, where no other can be made.
        Hosts,
        None,
    }

    /// `sandbox-exec` becomes the program only once the profile is on: when it can't be, nothing starts.
    pub(crate) fn boxed(profile: &str, program: &Path, home: &Path, places: &Places) -> Command {
        let mut cmd = Command::new(SANDBOX);
        cmd.arg("-p").arg(profile);
        let given = [
            ("PROGRAM", real(program)),
            ("JAVA", home.to_path_buf()),
            ("JAR", real(&places.jar)),
            ("DISC", real(&places.disc)),
            ("TEMP", real(&places.temp)),
            ("STORE", real(&places.store)),
        ];
        for (name, path) in given {
            let mut d = std::ffi::OsString::from(format!("{name}="));
            d.push(path);
            cmd.arg("-D").arg(d);
        }
        // By its real path, which is the one the profile lets start.
        cmd.arg(real(program));
        cmd
    }

    /// Tries the profile on a program that does nothing.
    fn which() -> Which {
        static IS: OnceLock<Which> = OnceLock::new();
        *IS.get_or_init(|| {
            let nowhere = Path::new("/var/empty").to_path_buf();
            let places = Places { jar: nowhere.clone(), disc: nowhere.clone(), temp: nowhere.clone(), store: nowhere.clone() };
            let tried = boxed(PROFILE, Path::new("/usr/bin/true"), &nowhere, &places).env_clear().stdin(Stdio::null()).output();
            match tried {
                Ok(o) if o.status.success() => Which::Ours,
                // Only a program in a box is refused either of these.
                Ok(o) if String::from_utf8_lossy(&o.stderr).contains("sandbox_apply: Operation not permitted") => Which::Hosts,
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Which::Hosts,
                _ => Which::None,
            }
        })
    }

    pub(super) fn outer_box() -> OuterBox {
        if which() == Which::Ours { OuterBox::ALL } else { OuterBox::default() }
    }

    pub(super) fn hosted() -> bool {
        which() == Which::Hosts
    }

    /// The command that starts Java in the box.
    pub(crate) fn command(java: &Path, places: &Places) -> std::io::Result<Command> {
        let mut cmd = if which() == Which::Ours { boxed(PROFILE, java, &java_home(java), places) } else { Command::new(java) };
        // SAFETY: `modest` makes system calls only, on its own stack.
        unsafe {
            cmd.pre_exec(modest);
        }
        Ok(cmd)
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) mod windows {
    use super::{OuterBox, Places, java_home};
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock, PoisonError};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TokenIsAppContainer};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
    use witty_sandbox::Sandbox;

    /// The box's name: an AppContainer of this name stays on the computer, with nothing of its own.
    const NAME: &str = "WittyBluray.DiscJava";

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Which {
        Ours,
        /// This process is in an AppContainer already, and what it starts is in it too.
        Hosts,
        None,
    }

    /// Whether a process is in an AppContainer. `None` when it can't be told.
    fn in_container(process: HANDLE) -> Option<bool> {
        let mut token = std::ptr::null_mut();
        // SAFETY: the process handle is live; token receives a handle, closed below.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return None;
        }
        let (mut is, mut size) = (0_u32, 0_u32);
        // SAFETY: `is` has the size given; the token is ours, and is closed once.
        let ok = unsafe {
            let ok = GetTokenInformation(token, TokenIsAppContainer, (&raw mut is).cast(), size_of::<u32>() as u32, &mut size);
            CloseHandle(token);
            ok
        };
        (ok != 0).then_some(is != 0)
    }

    /// Whether Java's process is in the box, asked of Windows once it has started. Its job and the rest are given
    /// with the start itself, which fails without them.
    pub(crate) fn is_boxed(pid: u32) -> bool {
        // SAFETY: takes no pointers; gives a handle or none.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return false;
        }
        let is = in_container(process) == Some(true);
        // SAFETY: the handle is ours, and closed once.
        unsafe { CloseHandle(process) };
        is
    }

    fn which() -> Which {
        static IS: OnceLock<Which> = OnceLock::new();
        *IS.get_or_init(|| {
            // SAFETY: takes nothing; the handle of this process needs no closing.
            if in_container(unsafe { GetCurrentProcess() }) != Some(false) {
                Which::Hosts
            } else if Sandbox::new(NAME).prepare().is_ok() {
                Which::Ours
            } else {
                Which::None
            }
        })
    }

    pub(super) fn outer_box() -> OuterBox {
        if which() == Which::Ours { OuterBox::ALL } else { OuterBox::default() }
    }

    pub(super) fn hosted() -> bool {
        which() == Which::Hosts
    }

    /// The box for this Java and these places, or `None` when Java starts the usual way: in the host's, or in none.
    pub(crate) fn sandbox(java: &Path, places: &Places, memory: Option<u64>) -> io::Result<Option<Sandbox>> {
        if which() != Which::Ours {
            return Ok(None);
        }
        // A Java's own folder is told once: it walks every file. One whose permissions can't be changed may still be
        // open to every AppContainer, as Program Files is; if not, Java doesn't start, and that is said.
        static TOLD: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
        let home = java_home(java);
        let mut told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
        if !told.contains(&home) {
            let _ = Sandbox::new(NAME).read(&home).prepare();
            told.push(home);
        }
        drop(told);
        let mut s = Sandbox::new(NAME).read(&places.jar).read(&places.disc).write(&places.temp).write(&places.store);
        s.prepare()?;
        if let Some(m) = memory {
            s = s.memory(m);
        }
        Ok(Some(s))
    }

    /// Whether a program in the box ended because a library of the system's could not start in it
    /// (`STATUS_DLL_INIT_FAILED`), from how it ended: nothing of the program itself has run then.
    pub(crate) fn never_ran(status: &str) -> bool {
        status == format!("exit code: {}", 0xC000_0142_u32)
    }

    /// Takes a disc's storage back from the box once its Java has ended, so the next disc's can't read it.
    pub(crate) fn withdraw(store: &Path) {
        let _ = witty_sandbox::withdraw(NAME, store);
    }
}
