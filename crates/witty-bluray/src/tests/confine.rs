// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the outer box promises, tried from inside it by the system's own shell in Java's place: it reaches its own
//! places and nothing else. Skipped (with a line saying so) for what this system hasn't, unless WITTY_REQUIRE_BOX is
//! set, as on CI.

use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::bdj::confine::Places;
use crate::bdj::{outer_box, proc};
use crate::synth::TempDir;

fn there(has: bool, what: &str) -> bool {
    if !has {
        assert!(std::env::var_os("WITTY_REQUIRE_BOX").is_none(), "this run requires the box, and this system's has no part for {what}");
        eprintln!("skipped: no box for {what} here");
    }
    has
}

struct Room {
    dir: TempDir,
    places: Places,
}

fn room() -> Room {
    let dir = TempDir::new();
    let at = |n: &str| dir.path().join(n);
    for d in ["disc", "temp", "store"] {
        std::fs::create_dir(at(d)).unwrap();
    }
    std::fs::write(at("jar"), "jar").unwrap();
    std::fs::write(at("disc/file"), "disc").unwrap();
    std::fs::write(at("secret"), "TOPSECRET").unwrap();
    let places = Places { jar: at("jar"), disc: at("disc"), temp: at("temp"), store: at("store") };
    Room { dir, places }
}

/// Runs a program in the box, in Java's place: how it ended, and what it printed.
fn runs(places: &Places, program: &Path, args: &[&str]) -> (String, String) {
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    let mut s = proc::start(program, &args, places, None).expect("the program starts in the box");
    drop(s.stdin);
    let end = Instant::now() + Duration::from_secs(20);
    let ended = loop {
        if let Some(e) = s.process.try_wait().unwrap() {
            break e;
        }
        assert!(Instant::now() < end, "it did not end");
        std::thread::sleep(proc::LOOK);
    };
    let mut out = String::new();
    s.stdout.read_to_string(&mut out).unwrap();
    s.stderr.read_to_string(&mut out).unwrap();
    (ended.text, out)
}

/// Runs a line of the shell's own commands in the box, and gives what that printed. The shell has to have run: from
/// one that never did, nothing missing in its words would mean that anything was refused.
fn boxed(places: &Places, line: &str) -> String {
    let (ended, out) = if cfg!(windows) {
        let shell = format!("{}\\System32\\cmd.exe", std::env::var("SystemRoot").unwrap());
        runs(places, Path::new(&shell), &["/d", "/c", &format!("echo ALIVE& {line}")])
    } else {
        let shell = if Path::new("/bin/dash").exists() { "/bin/dash" } else { "/bin/sh" };
        runs(places, Path::new(shell), &["-c", &format!("echo ALIVE; {line}")])
    };
    let Some(said) = out.strip_prefix("ALIVE") else { panic!("the shell did not run in the box ({ended}): {out}") };
    said.trim_start().to_owned()
}

#[test]
fn it_uses_its_own_places_only() {
    if !there(outer_box().files, "files") {
        return;
    }
    let r = room();
    let at = |n: &str| r.dir.path().join(n).display().to_string();
    // It runs in `temp`. Windows' shell doesn't read the quotes a program's arguments are given, so there the names go
    // from that folder and need none.
    let near = |f: &str| format!("..\\{}", f.replace('/', "\\"));
    let read = |f: &str| if cfg!(windows) { format!("type {}", near(f)) } else { format!("read l < '{}'; echo \"got $l\"", at(f)) };
    let write = |f: &str| if cfg!(windows) { format!("echo x> {}", near(f)) } else { format!("echo x > '{}'", at(f)) };
    // Files written without a line's end: `read` gives what it got all the same.
    assert!(boxed(&r.places, &read("disc/file")).contains("disc"), "its disc");
    boxed(&r.places, &write("temp/a"));
    boxed(&r.places, &write("store/a"));
    assert!(Path::new(&at("temp/a")).exists() && Path::new(&at("store/a")).exists(), "its own places");
    assert!(!boxed(&r.places, &read("secret")).contains("TOPSECRET"), "a file outside was read");
    for f in ["secret", "new", "disc/file", "disc/new", "jar"] {
        boxed(&r.places, &write(f));
    }
    assert!(!Path::new(&at("new")).exists() && !Path::new(&at("disc/new")).exists(), "a file was made outside");
    for (f, held) in [("secret", "TOPSECRET"), ("disc/file", "disc"), ("jar", "jar")] {
        assert_eq!(std::fs::read_to_string(at(f)).unwrap(), held, "{f} was changed");
    }
}

/// Only a folder that is a Java's is opened to the box: never the disk's root, or `/usr`, for a program found there.
#[test]
fn only_a_javas_own_folder_is_opened() {
    let dir = TempDir::new();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join("bin")).unwrap();
    let java = root.join("bin").join(if cfg!(windows) { "java.exe" } else { "java" });
    std::fs::write(&java, "").unwrap();
    let home = |p: &Path| crate::bdj::confine::java_home(p);
    assert_eq!(home(&java), java, "no Java there");
    std::fs::create_dir(root.join("lib")).unwrap();
    std::fs::write(root.join("lib/modules"), "").unwrap();
    assert_eq!(home(&java), root);
    if cfg!(unix) {
        assert_ne!(home(Path::new("/bin/sh")), Path::new("/"));
    }
}

#[test]
fn it_starts_no_program() {
    if !there(outer_box().programs, "programs") {
        return;
    }
    let r = room();
    let line = if cfg!(windows) { "%SystemRoot%\\System32\\whoami.exe && echo STARTED" } else { "/bin/ls / && echo STARTED" };
    let out = boxed(&r.places, line);
    assert!(!out.contains("STARTED"), "{out}");
}

/// Which programs start in Windows' box, the plainest first: one that says a word, the same loading what a window
/// needs, and Java. All are run before any is judged, so one run tells where it stops.
#[cfg(windows)]
#[test]
fn programs_start_in_the_box() {
    if !there(outer_box().whole(), "everything") {
        return;
    }
    let mut r = room();
    let me = std::env::current_exe().unwrap();
    r.places.jar = me.clone(); // what it may read besides the disc
    let child = |what: &str| runs(&r.places, &me, &["--exact", &format!("tests::confine::{what}"), "--ignored", "--nocapture"]);
    let shell = std::path::PathBuf::from(format!("{}\\System32\\cmd.exe", std::env::var("SystemRoot").unwrap()));
    let mut tried = vec![
        ("a plain program", "ALIVE", child("child_says_a_word")),
        ("one that loads user32", "LOADED user32.dll", child("child_loads_a_windows_parts")),
        ("the shell", "ALIVE", runs(&r.places, &shell, &["/d", "/c", "echo", "ALIVE"])),
    ];
    if let Some(home) = std::env::var_os("WMS_TEST_JAVA").map(std::path::PathBuf::from).filter(|h| h.is_dir()) {
        let java = home.join("bin\\java.exe");
        tried.push(("java -version", "version", runs(&r.places, &java, &["-version"])));
        // Now that the box was told of Java's folder: can it be read? Names with their own argument, so quotes are right.
        let release = home.join("release").display().to_string();
        tried.push(("Java's folder is read", "JAVA_VERSION", runs(&r.places, &shell, &["/d", "/c", "type", &release])));
        // One of its libraries, copied byte for byte to the box's own folder. Not `dir`: that asks about the whole drive
        // too, which the box refuses.
        let dll = home.join("bin\\jli.dll");
        let (ended, mut out) = runs(&r.places, &shell, &["/d", "/c", "type", &dll.display().to_string(), ">", "copied.dll"]);
        if std::fs::read(r.places.temp.join("copied.dll")).ok() == Some(std::fs::read(&dll).unwrap()) {
            out.push_str("THE SAME");
        }
        tried.push(("one of Java's libraries is read", "THE SAME", (ended, out)));
    }
    let mut failed = Vec::new();
    for (name, want, (ended, out)) in tried {
        // A line of its own for a library, as "NOT LOADED" holds the same words.
        let ok = if want.starts_with("LOADED") { out.lines().any(|l| l.trim() == want) } else { out.contains(want) };
        eprintln!("{name}: {} ({ended})\n    {}", if ok { "ran" } else { "DID NOT RUN" }, out.trim().replace('\n', "\n    "));
        if !ok {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "did not run in the box: {failed:?}");
}

/// Windows' own word for "it never ran" is told from a program's own end.
#[cfg(windows)]
#[test]
fn a_program_that_never_ran_is_known() {
    use crate::bdj::confine::sys::never_ran;
    assert!(never_ran("exit code: 3221225794"));
    assert!(!never_ran("exit code: 0") && !never_ran("exit code: 1"));
}

/// What `programs_start_in_the_box` starts there.
#[cfg(windows)]
#[test]
#[ignore = "run in the box by another test"]
fn child_says_a_word() {
    println!("ALIVE");
}

/// The same, with the libraries a Java loads as it starts.
#[cfg(windows)]
#[test]
#[ignore = "run in the box by another test"]
#[allow(unsafe_code)]
fn child_loads_a_windows_parts() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
    }
    for lib in ["advapi32.dll", "gdi32.dll", "user32.dll", "shell32.dll"] {
        let w: Vec<u16> = lib.encode_utf16().chain([0]).collect();
        println!("\nloading {lib}");
        // SAFETY: a system library's name, ended with a zero.
        if unsafe { LoadLibraryW(w.as_ptr()) }.is_null() {
            println!("NOT LOADED {lib}: {}", std::io::Error::last_os_error());
        } else {
            println!("LOADED {lib}");
        }
    }
}

#[cfg(unix)]
#[test]
fn it_signals_no_other_process() {
    if !there(outer_box().others, "other programs") {
        return;
    }
    let r = room();
    let out = boxed(&r.places, &format!("kill -0 {} && echo REACHED; kill -0 $$ && echo itself", std::process::id()));
    assert!(!out.contains("REACHED") && out.contains("itself"), "{out}");
}

/// What was said to be held has to be, each part of it.
#[test]
fn less_than_was_said_is_not_kept() {
    use crate::bdj::OuterBox;
    use crate::bdj::confine::kept;
    let all = OuterBox { files: true, network: true, programs: true, others: true };
    assert!(kept(all, all) && kept(OuterBox::default(), OuterBox::default()) && kept(OuterBox { files: false, ..all }, all));
    for less in [
        OuterBox { files: false, ..all },
        OuterBox { network: false, ..all },
        OuterBox { programs: false, ..all },
        OuterBox { others: false, ..all },
    ] {
        assert!(!kept(all, less), "{less:?}");
    }
}

/// The kernel takes back a part of the box after it was said to be there: nothing starts.
#[cfg(target_os = "linux")]
#[test]
fn without_a_part_of_its_box_nothing_starts() {
    use seccompiler::{SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter, SeccompRule};
    if !there(outer_box().whole(), "everything") {
        return;
    }
    let set = SeccompCondition::new(0, SeccompCmpArgLen::Dword, SeccompCmpOp::Eq, 22).unwrap(); // PR_SET_SECCOMP
    let set = vec![SeccompRule::new(vec![set]).unwrap()];
    let refused = [
        ("nothing", vec![]),
        ("making the rules", vec![(libc::SYS_landlock_create_ruleset, vec![])]),
        ("adding to the rules", vec![(libc::SYS_landlock_add_rule, vec![])]),
        ("the rules", vec![(libc::SYS_landlock_restrict_self, vec![])]),
        ("the filters", vec![(libc::SYS_seccomp, vec![]), (libc::SYS_prctl, set)]),
    ];
    for (what, calls) in refused {
        // A filter holds for one thread and what it starts.
        let started = std::thread::spawn(move || {
            let r = room();
            if !calls.is_empty() {
                let arch = std::env::consts::ARCH.try_into().unwrap();
                let f = SeccompFilter::new(calls.into_iter().collect(), SeccompAction::Allow, SeccompAction::Errno(38), arch).unwrap();
                let f: seccompiler::BpfProgram = f.try_into().unwrap();
                seccompiler::apply_filter(&f).unwrap();
            }
            let line = format!("echo x > '{}'", r.dir.path().join("temp/ran").display());
            let shell = if Path::new("/bin/dash").exists() { "/bin/dash" } else { "/bin/sh" };
            let started = proc::start(Path::new(shell), &["-c".to_string(), line], &r.places, None);
            let ok = started.is_ok();
            if let Ok(mut s) = started {
                while s.process.try_wait().unwrap().is_none() {
                    std::thread::sleep(proc::LOOK);
                }
            }
            (ok, r.dir.path().join("temp/ran").exists())
        });
        let all = what == "nothing";
        assert_eq!(started.join().unwrap(), (all, all), "refused: {what}");
    }
}

/// A profile that can't be put on starts nothing: a broken one, and any inside another box. In that other box
/// nothing is said to be held.
#[cfg(target_os = "macos")]
#[test]
fn without_its_box_nothing_starts() {
    use crate::bdj::confine::macos::boxed;
    let r = room();
    let home = Path::new("/var/empty");
    let open = "(version 1)(allow default)";
    let ran = |mut c: std::process::Command| String::from_utf8_lossy(&c.output().unwrap().stdout).contains("ran");
    let sh = |profile: &str| {
        let mut c = boxed(profile, Path::new("/bin/dash"), home, &r.places);
        c.args(["-c", "echo ran"]);
        c
    };
    let closed = "(version 1)(allow default)(deny network*)";
    assert!(ran(sh(closed)), "a box of its own starts it");
    assert!(!ran(sh("(version 1)(no such rule)")), "a broken profile");
    // One that closes nothing would pass there, as nothing has to be put on for it.
    let inner = sh(closed);
    let mut outer = boxed(open, Path::new(inner.get_program()), home, &r.places);
    outer.args(inner.get_args());
    assert!(!ran(outer), "a box in a box");
}

/// The filter knows the process's own number only once the child puts it in.
#[cfg(target_os = "linux")]
#[test]
fn the_filter_takes_the_childs_number() {
    let [mut first, second] = crate::bdj::confine::linux::filters().unwrap().expect("this processor has filters");
    let calls = if cfg!(target_arch = "x86_64") { 4 } else { 2 }; // kill and tgkill, and once more for x32
    assert_eq!(crate::bdj::confine::linux::own(&mut first, 7), calls);
    assert_eq!(crate::bdj::confine::linux::own(&mut first, 7), 0);
    assert!(!second.is_empty());
}

/// Where the system lets it have namespaces, it has a network and user of its own too.
#[cfg(target_os = "linux")]
#[test]
fn it_has_a_network_and_user_of_its_own() {
    if !crate::bdj::confine::linux::namespaces() {
        assert!(std::env::var_os("WITTY_REQUIRE_NAMESPACES").is_none(), "user namespaces are refused here, and the run requires them");
        eprintln!("skipped: user namespaces aren't allowed here");
        return;
    }
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let r = room();
    let show = |f: &str| boxed(&r.places, &format!("while read -r l; do echo \"$l\"; done < {f}"));
    let dev = show("/proc/net/dev");
    assert!(dev.contains("lo:"), "{dev}");
    for line in dev.lines().skip(2) {
        if let Some((name, _)) = line.trim().split_once(':') {
            assert_eq!(name, "lo", "it sees the network interface {name:?}");
        }
    }
    // The listener above is in the server's network: the confined process can't see it.
    let port = format!(":{:04X} ", l.local_addr().unwrap().port());
    assert!(!show("/proc/net/tcp").contains(&port), "it sees the server's own sockets");
    let me = std::fs::read_to_string("/proc/self/status").unwrap();
    let id = |key: &str| me.lines().find(|l| l.starts_with(key)).unwrap().split_whitespace().nth(1).unwrap().to_string();
    for (file, id) in [("/proc/self/uid_map", id("Uid:")), ("/proc/self/gid_map", id("Gid:"))] {
        let map = show(file);
        assert_eq!(map.split_whitespace().collect::<Vec<_>>(), [&id, &id, "1"], "only the server's own is mapped");
    }
    assert_eq!(show("/proc/self/setgroups").trim(), "deny", "it can't take on other groups");
}
