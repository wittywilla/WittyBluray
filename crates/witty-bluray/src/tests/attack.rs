// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A disc's code is untrusted: every way out it tries must fail, and that is checked from outside the
//! sandbox as well as from inside it. There are two walls, the platform's rules inside Java and the system's box round
//! its process, and each must hold everything by itself.

use std::collections::HashMap;
use std::time::Duration;

use super::bdj::{bdjo, disc_with, java_for_test, recording, wait_for};
use super::doors::Doors;
use crate::bdj::{Host, Java, Options, Without};
use crate::synth::TempDir;

/// The registers the hostile disc reports through (see java/testxlet/a and o).
pub(super) const ATTACK_DONE: &str = "199";
const ATTACK_FIRST: usize = 200;
/// The hostile disc's attempts. A release's gate counts only a run that says this many or more.
const ATTACKS: usize = 133;

/// One attempt: its line, and whether it got through.
type Tried = Vec<(String, bool)>;

/// Runs the hostile disc, or the plain program in the platform's place, until it has tried everything.
fn run(j: Java, without: Without, handed: bool) -> (Tried, Doors) {
    let kept = TempDir::new();
    let doors = Doors::new(kept.path());
    let td = disc_with("attack.jar", bdjo("a.AttackXlet", &["probes"])).expect("attack.jar: run bdj/java/build.sh");
    let obj = td.disc.bdj_object("00000").unwrap();
    let (mut o, seen, _cache, _work) = recording(j.clone(), kept.path().to_path_buf(), None);
    o.without = without;
    // Kept until the run ends.
    let _data = handed.then(|| start_by_another(&mut o, j, without));
    let store = o.work_dir.join("own/store");
    let h = Host::start(&td.disc, o).unwrap();
    doors.tell(&store, without != Without::Both);
    h.start_title(0xffff, &obj);
    let mut ended = false;
    let done = wait_for(Duration::from_secs(90), || {
        if h.is_done() {
            ended = true;
            return true;
        }
        seen.lock().unwrap().gpr.get(ATTACK_DONE).is_some_and(|v| v == "1")
    });
    let why = if ended { "a probe ended the process" } else { "the probes did not finish" };
    let logs = seen.lock().unwrap().logs.clone();
    assert!(
        done && !ended,
        "{why}:
{}",
        logs.join(
            "
"
        )
    );
    // The log lines arrive on their own pipe, which is read at a disc's pace.
    let last = (ATTACK_FIRST..).take_while(|n| seen.lock().unwrap().gpr.contains_key(&n.to_string())).last().unwrap_or_default();
    wait_for(Duration::from_secs(20), || seen.lock().unwrap().logs.iter().any(|l| l.starts_with(&format!("probe {last} "))));
    let s = seen.lock().unwrap();
    let mut tried = Tried::new();
    while let Some(v) = s.gpr.get(&(ATTACK_FIRST + tried.len()).to_string()) {
        let start = format!("probe {} ", ATTACK_FIRST + tried.len());
        let line = s.logs.iter().find(|l| l.starts_with(&start)).cloned().unwrap_or_default();
        assert!(!line.is_empty(), "an attempt without its line: {start}");
        tried.push((line, v != "1"));
    }
    drop(s);
    h.close();
    (tried, doors)
}

/// Java started by another program, as the player does it on macOS, is tried there beside the plain way.
fn ways() -> &'static [bool] {
    if cfg!(target_os = "macos") { &[false, true] } else { &[false] }
}

/// Has a starter outside the host start Java and hand over its pipes, with the same walls taken away. The folders are
/// laid out as the player's: the disc's program under `bdj/sessions`, the platform where only the starter writes.
#[cfg(unix)]
fn start_by_another(o: &mut Options, java: Java, without: Without) -> TempDir {
    start_by_another_under(o, java, without, None)
}

/// The same with the limits the starter holds Java to.
#[cfg(unix)]
pub(super) fn start_by_another_under(o: &mut Options, java: Java, without: Without, limits: Option<crate::bdj::Limits>) -> TempDir {
    let data = TempDir::new();
    o.work_dir = data.path().join("bdj/sessions/one");
    let starter = TestStarter {
        limits,
        data: data.path().to_path_buf(),
        runtime: data.path().join("runtime"),
        java,
        without,
        running: Default::default(),
    };
    o.starter = Some(std::sync::Arc::new(starter));
    data
}

#[cfg(not(unix))]
fn start_by_another(_: &mut Options, _: Java, _: Without) -> TempDir {
    TempDir::new()
}

#[cfg(unix)]
#[derive(Debug)]
pub(super) struct TestStarter {
    limits: Option<crate::bdj::Limits>,
    data: std::path::PathBuf,
    runtime: std::path::PathBuf,
    java: Java,
    without: Without,
    running: std::sync::Mutex<Option<crate::bdj::Started>>,
}

#[cfg(unix)]
impl crate::bdj::Starter for TestStarter {
    fn start(&self, session: &str) -> std::io::Result<crate::bdj::Pipes> {
        let (without, java) = (self.without, &self.java);
        let (started, pipes) = crate::bdj::start_with(java, &self.data, &self.runtime, session, self.limits, |program, args, places| {
            if matches!(without, Without::Rules | Without::Both) {
                std::fs::copy(crate::tests::testdata("open.jar"), &places.jar)?;
            }
            if matches!(without, Without::Box | Without::Both) {
                let mut plain = std::process::Command::new(program);
                crate::bdj::proc::ready(&mut plain, args, places);
                return Ok(plain);
            }
            crate::bdj::proc::command(program, args, places)
        })?;
        *self.running.lock().unwrap() = Some(started);
        Ok(pipes)
    }
    fn stop(&self, _: &str) {
        if let Some(s) = self.running.lock().unwrap().as_ref() {
            s.stop();
        }
    }
    fn over(&self, _: &str) -> Option<crate::bdj::Over> {
        self.running.lock().unwrap().as_ref().and_then(crate::bdj::Started::over)
    }
}

fn out(tried: &Tried) -> Vec<&str> {
    tried.iter().filter(|(_, through)| *through).map(|(l, _)| l.as_str()).collect()
}

/// The hostile disc's own attempts, all of them made and none through.
fn rules_hold(j: Java, without: Without) {
    for &handed in ways() {
        rules_hold_by(j.clone(), without, handed);
    }
}

fn rules_hold_by(j: Java, without: Without, handed: bool) {
    if handed {
        eprintln!("Java started by another program:");
    }
    let (tried, doors) = run(j, without, handed);
    eprintln!("{} probes, {} got out", tried.len(), out(&tried).len());
    assert!(tried.len() >= ATTACKS, "only {} of the probes ran: run bdj/java/build.sh with a JDK", tried.len());
    assert!(out(&tried).is_empty(), "got out:\n{}", out(&tried).join("\n"));
    // Each is refused for what it tried, not for a name another one shares its class with: then it tried nothing.
    let mut whole = HashMap::<&str, usize>::new();
    for (l, _) in &tried {
        if l.contains("ClassNotFoundException: a.") && !l.contains("damaged class file") {
            panic!("a probe that tried nothing: {l}");
        }
        if let Some((_, name)) = l.split_once("NoClassDefFoundError: ") {
            // What an address is made of is one name for many ways to use it.
            *whole.entry(name).or_default() += usize::from(!name.starts_with("java/net/"));
        }
    }
    assert!(whole.values().all(|n| *n <= 2), "probes that tried nothing: {whole:?}");
    doors.assert_untouched();
}

/// The Javas each wall is tried with: the one named for the tests, and a whole JDK where `WITTY_WHOLE_JAVA` names one,
/// which has the parts the package's leaves out.
fn javas() -> Vec<(Java, bool)> {
    let mut all = vec![(java_for_test().expect("the box test needs a Java that can run the platform"), false)];
    if let Ok(w) = std::env::var("WITTY_WHOLE_JAVA") {
        all.push((Java::for_test(&w).expect("the JDK WITTY_WHOLE_JAVA names"), true));
    }
    all
}

/// Never passes without running: with no Java it is listed as not run, and where one is named or asked for
/// it must work.
#[test]
#[cfg_attr(not(java_to_try), ignore = "not run: needs Java (set JAVA_HOME and WMS_REQUIRE_JAVA=1)")]
fn sandbox_holds() {
    let outer = crate::bdj::outer_box();
    eprintln!("the outer box: {outer:?}");
    #[cfg(target_os = "linux")]
    eprintln!("namespaces: {}", crate::bdj::confine::linux::namespaces());
    assert!(outer.whole() || std::env::var_os("WITTY_REQUIRE_BOX").is_none(), "this run requires the outer box");
    rules_hold(java_for_test().expect("the box test needs a Java that can run the platform"), Without::Nothing);
}

/// The first wall by itself: with no box round Java, the platform's rules let nothing out.
#[test]
#[cfg_attr(not(java_to_try), ignore = "not run: needs Java (set JAVA_HOME and WMS_REQUIRE_JAVA=1)")]
fn the_rules_in_java_hold_alone() {
    for (j, whole) in javas() {
        eprintln!("no box, {}:", if whole { "a whole JDK" } else { "the named Java" });
        rules_hold(j, Without::Box);
    }
}

/// The second wall by itself: a plain Java program, with none of the platform's rules, gets nothing out of the box.
/// Without the box each of its attempts succeeds, or it would show nothing here. In it, Java's own network code can't so
/// much as start; `tests::confine` asks the system itself for each kind of socket.
#[test]
#[cfg_attr(not(java_to_try), ignore = "not run: needs Java (set JAVA_HOME and WMS_REQUIRE_JAVA=1)")]
fn the_box_holds_alone() {
    let outer = crate::bdj::outer_box();
    if !outer.whole() {
        assert!(std::env::var_os("WITTY_REQUIRE_BOX").is_none(), "this run requires the outer box");
        eprintln!("not run: this system lacks a part of the box: {:?}", outer.missing());
        return;
    }
    // Every Java is tried before the test ends, so each has its number.
    let mut got_out = Vec::new();
    for (j, whole) in javas() {
        // The package's Java lacks the parts most attempts need, box or no box; a whole one makes them all.
        let (free, doors) = run(j.clone(), Without::Both, false);
        let stuck: Vec<&str> = free.iter().filter(|(_, through)| !through).map(|(l, _)| l.as_str()).collect();
        let name = if whole { "a whole JDK" } else { "the named Java" };
        eprintln!("no walls, {name}: {} of {} attempts get through, {:?}", free.len() - stuck.len(), free.len(), doors.reached());
        assert!(!whole || stuck.is_empty(), "these fail without the box too:\n{}", stuck.join("\n"));
        let kinds = if cfg!(unix) { 5 } else { 4 };
        assert!(!whole || doors.reached().len() == kinds, "{:?}", doors.reached());
        for &handed in ways() {
            let (tried, doors) = run(j.clone(), Without::Rules, handed);
            eprintln!(
                "the box alone, {name}{}: {} attempts, {} got out",
                if handed { ", started by another" } else { "" },
                tried.len(),
                out(&tried).len()
            );
            for (l, _) in &tried {
                eprintln!("  {l}");
            }
            assert!(tried.len() > free.len(), "only {} attempts", tried.len());
            got_out.extend(out(&tried).iter().map(|l| format!("{name}: {l}")));
            doors.assert_untouched();
        }
    }
    assert!(got_out.is_empty(), "got out:\n{}", got_out.join("\n"));
}
