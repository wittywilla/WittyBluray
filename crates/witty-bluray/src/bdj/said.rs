// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What may cross between a disc's Java and this program. What Java says is a disc's to choose: each message has a
//! kind from the list here, that kind's number of arguments, and nothing but numbers in them, each within its bounds.
//! They are written anew from the numbers read, so no text of a disc's gets further than the log. Anything else ends
//! the process. What Java is told is held to a list too.

use super::Event;

/// One argument.
#[derive(Clone, Copy)]
enum Arg {
    /// A whole number between these.
    Int(i64, i64),
    /// Seconds or a speed, between these.
    Real(f64, f64),
}

const ID: Arg = Arg::Int(i32::MIN as i64, i32::MAX as i64);
const WORD: Arg = Arg::Int(0, u32::MAX as i64);
/// A place on a disc's playlist: a disc holds hours, not years.
const TIME: Arg = Arg::Real(0.0, 10_000_000.0);

/// What each kind of message holds.
fn holds(kind: &str) -> Option<&'static [Arg]> {
    Some(match kind {
        "stop" | "pause" | "resume" => &[],
        "play" => &[ID, ID, ID, TIME],
        "seek" => &[TIME],
        "rate" => &[Arg::Real(-1000.0, 1000.0)],
        "video" => &[ID, ID, ID, ID],
        "sound" | "title" | "appstarted" | "appdestroyed" | "appfailed" => &[ID],
        "psr" => &[Arg::Int(0, 127), WORD],
        "gpr" => &[Arg::Int(0, 4095), WORD],
        "pointer" => &[Arg::Int(0, 1)],
        _ => return None,
    })
}

fn number(a: Arg, s: &str) -> Option<String> {
    if s.is_empty() || s.len() > 32 {
        return None;
    }
    match a {
        Arg::Int(low, high) => s.parse::<i64>().ok().filter(|n| (low..=high).contains(n)).map(|n| n.to_string()),
        Arg::Real(low, high) => s.parse::<f64>().ok().filter(|n| (low..=high).contains(n)).map(|n| n.to_string()),
    }
}

/// The event a message is, or `None` when it is no message there is.
pub(crate) fn event<S: AsRef<str>>(kind: &str, args: &[S]) -> Option<Event> {
    let holds = holds(kind)?;
    if holds.len() != args.len() {
        return None;
    }
    let args = holds.iter().zip(args).map(|(h, a)| number(*h, a.as_ref())).collect::<Option<Vec<_>>>()?;
    Some(Event { kind: kind.to_string(), args })
}

/// Words for a person or a log that came from the other process: short, on one line, and nothing a page or a terminal
/// could take for more than words.
pub(crate) fn words(s: &str, most: usize) -> String {
    let plain = |c: &char| !c.is_control() && !matches!(c, '<' | '>' | '&' | '"' | '\'' | '`');
    s.chars().filter(plain).take(most).collect()
}

/// A Java's version, as it says it: `25.0.5.1`.
pub(crate) fn version(s: &str) -> Option<&str> {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+');
    (!s.is_empty() && s.len() <= 40 && s.chars().all(ok)).then_some(s)
}

/// Whether a line may go to Java: one of the messages there are, on one line. None of them names a server, an address,
/// a person or a file of this computer.
pub(crate) fn may_go_in(line: &str) -> bool {
    let kind = line.split(' ').next().unwrap_or_default();
    let known = [
        "psr",
        "gpr",
        "title",
        "app",
        "cache",
        "start",
        "stopapps",
        "retitle",
        "keep",
        "key",
        "pointer",
        "time",
        "ended",
        "plinfo",
        "playfailed",
    ];
    known.contains(&kind) && line.len() <= 1 << 20 && !line.contains(['\r', '\n'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_messages_with_numbers_in_bounds() {
        for ok in ["stop", "play 1 -1 -1 0.0", "play 800 0 2 12.5", "seek 1.0E-5", "rate -2.0", "video 0 0 1920 1080", "psr 127 4294967295"]
        {
            let w: Vec<&str> = ok.split(' ').collect();
            assert!(event(w[0], &w[1..]).is_some(), "{ok}");
        }
        for bad in [
            "",
            "exit",
            "limit too much",
            "ready",
            "stop 1",
            "play 1",
            "play 1 -1 -1 NaN",
            "play 1 -1 -1 inf",
            "play x -1 -1 0",
            "play 1 -1 -1 -5",
            "seek",
            "seek 1e300",
            "sound /etc/passwd",
            "sound 99999999999",
            "psr 128 0",
            "psr -1 0",
            "gpr 4096 0",
            "gpr 1 -1",
            "gpr 1 4294967296",
            "title <b>",
            "pointer 2",
            "appfailed",
            "appfailed 1 words",
            "open http://example.invalid/",
            "PLAY 1 -1 -1 0",
            "gpr 1  2",
        ] {
            let w: Vec<&str> = bad.split(' ').collect();
            assert!(event(w[0], &w[1..]).is_none(), "{bad}");
        }
        // Written anew: what comes out is the number, however it was put.
        assert_eq!(event("sound", &["+007"]).unwrap().args, ["7"]);
        assert_eq!(event("seek", &["1.50"]).unwrap().args, ["1.5"]);
    }

    #[test]
    fn words_hold_nothing_but_words() {
        assert_eq!(words("a <b onclick=\"x\">'&`\n\u{1b}[2Jend", 100), "a b onclick=x[2Jend");
        assert_eq!(words(&"x".repeat(500), 200).len(), 200);
        assert!(version("25.0.5.1").is_some() && version("25 <b>").is_none() && version("").is_none());
    }

    #[test]
    fn only_known_lines_go_in() {
        assert!(may_go_in("key 38") && may_go_in("plinfo 1 2.0 - -") && may_go_in("ended"));
        assert!(!may_go_in("quit") && !may_go_in("") && !may_go_in("server example") && !may_go_in("key 1\nquit"));
    }
}
