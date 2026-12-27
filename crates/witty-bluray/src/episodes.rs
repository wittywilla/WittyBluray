// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The second half of the ranking: a TV disc's episodes, a film's editions, the class of every
//! playlist, the play-all playlist's parts, the disc-wide warnings, how sure the pick is, and the
//! comparison with a second opinion.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use crate::consistency::fmt_dur;
use crate::heuristics::{
    CLASS_ALTERNATE, CLASS_DECOY, CLASS_DUPLICATE, CLASS_EPISODE, CLASS_EXTRA, CLASS_FEATURETTE, CLASS_INTRO, CLASS_MAIN, CLASS_MENU,
    CLASS_PLAY_ALL, CLASS_STUB, CLASS_TRAILER, Candidate, DOUBLE_HALF_SEC, DOUBLE_TOLERANT, Disagreement, EPISODE_TOLERANT, Edition,
    Episode, Evidence, FEATURETTE_SEC, Feat, Flag, FxMap, FxSet, MAX_EPISODE_SEC, MIN_EPISODE_SEC, MIN_FEATURE_SEC, Part, Ranking, Rk,
    STUB_SEC, SecondOpinion, SecondOpinionReport, SegKey, TRAILER_SEC, clip_number, is_decoy, is_menu, overlap, plural_word, round1,
};
use crate::open::Disc;

fn count(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

fn chapter_count(f: &Feat) -> i32 {
    count(f.pl.chapters().map_or(0, |c| c.len()))
}

/// Finds a TV disc's episodes: several clean playlists of about the same length (within 15% of
/// their median) that don't share their video, and optionally one "play all" playlist that plays
/// their segments one after another. The same rules as the DVD engine's titles. One of them may be as long as two.
pub(crate) fn detect_episodes(r: &mut Ranking, rk: &mut Rk) {
    let mut pool: Vec<usize> = (0..rk.feats.len())
        .filter(|&i| {
            let f = &rk.feats[i];
            let c = &f.c;
            f.eligible
                && f.video
                && !is_decoy(f)
                && !c.flags.has(Flag::DUPLICATE)
                && !f.seq.is_empty()
                && c.distinct >= MIN_EPISODE_SEC
                && c.distinct <= MAX_EPISODE_SEC
        })
        .collect();
    pool.sort_by(|&a, &b| {
        let (a, b) = (&rk.feats[a].c, &rk.feats[b].c);
        a.distinct.partial_cmp(&b.distinct).unwrap_or(Ordering::Equal).then_with(|| a.playlist_num.cmp(&b.playlist_num))
    });
    let dist: Vec<f64> = pool.iter().map(|&i| rk.feats[i].c.distinct).collect();
    // The largest window of playlists within +-15% of its median. Every window is tried on a disc
    // of a few hundred candidates; past that the upper end only moves forward as the lower end
    // does, which is one pass and finds the same window unless lengths are spread very unevenly.
    let fits = |i: usize, j: usize| {
        let med = dist[i + (j - i) / 2];
        dist[i] >= med * (1.0 - EPISODE_TOLERANT) && dist[j - 1] <= med * (1.0 + EPISODE_TOLERANT)
    };
    let mut best: &[usize] = &[];
    if pool.len() <= 512 {
        for i in 0..pool.len() {
            let mut j = pool.len();
            while j > i && j - i > best.len() {
                if fits(i, j) {
                    best = &pool[i..j];
                    break;
                }
                j -= 1;
            }
        }
    } else {
        let mut j = 0;
        for i in 0..pool.len() {
            j = j.max(i + 1);
            while j < pool.len() && fits(i, j + 1) {
                j += 1;
            }
            if j - i > best.len() && fits(i, j) {
                best = &pool[i..j];
            }
        }
    }
    let mut eps = apart(rk, best.to_vec());
    // A long first episode beside others of the usual length: the length of two of them, with a chapter where the
    // second begins. Without a play-all or a third of a length only that tells such a disc from a film's.
    let double = double_episode(rk, &pool).filter(|(_, others)| others.len() >= eps.len());
    if let Some((_, others)) = &double {
        eps.clone_from(others);
    }
    if eps.len() < 2 {
        return;
    }
    // A play-all playlist holds (nearly) every segment of every episode, or at least their clips,
    // and lasts about as long as all of them together.
    let sum: f64 = eps.iter().map(|&e| rk.feats[e].c.distinct).sum();
    let in_eps: HashSet<usize> = eps.iter().copied().collect();
    let mut play_all: Option<usize> = None;
    let mut tried = 0;
    for &fi in &rk.order {
        let f = &rk.feats[fi];
        if in_eps.contains(&fi) || !f.eligible || is_decoy(f) || f.seq.is_empty() {
            continue;
        }
        if f.c.distinct < sum * (1.0 - EPISODE_TOLERANT) || f.c.distinct > sum * (1.0 + EPISODE_TOLERANT) {
            continue;
        }
        tried += 1;
        if tried > 64 {
            break;
        }
        let covers = eps.iter().all(|&e| {
            let e = &rk.feats[e];
            overlap(&e.set, &f.set) * 10 >= e.set.len() * 9 || covers_clips(f, e)
        });
        if covers && play_all.is_none_or(|p| f.c.playlist_num < rk.feats[p].c.playlist_num) {
            play_all = Some(fi);
        }
    }
    let double = double.filter(|_| play_all.is_none()).map(|(long, _)| long);
    if play_all.is_none() && eps.len() < 3 && double.is_none() {
        return; // two playlists of a length is no TV disc
    }
    eps.extend(double);
    // Viewing order: where each episode starts inside the play-all playlist, else by first clip,
    // else by playlist number.
    let mut pos: HashMap<usize, usize> = HashMap::new();
    if let Some(pa) = play_all {
        let mut at: HashMap<u32, usize> = HashMap::new();
        for (i, k) in rk.feats[pa].seq.iter().enumerate() {
            at.entry(k.clip).or_insert(i);
        }
        for &e in &eps {
            pos.insert(e, at.get(&rk.feats[e].seq[0].clip).copied().unwrap_or(0));
        }
    }
    {
        let feats = &rk.feats;
        let names = &rk.names;
        eps.sort_by(|&a, &b| {
            if play_all.is_some() && pos[&a] != pos[&b] {
                return pos[&a].cmp(&pos[&b]);
            }
            let (ca, cb) = (feats[a].seq[0].clip, feats[b].seq[0].clip);
            if ca != cb {
                let (na, nb) = (names[ca as usize], names[cb as usize]);
                return match (clip_number(na), clip_number(nb)) {
                    (Some(x), Some(y)) => x.cmp(&y),
                    _ => na.cmp(nb),
                };
            }
            feats[a].c.playlist_num.cmp(&feats[b].c.playlist_num)
        });
    }
    let total = eps.len() + usize::from(double.is_some());
    let mut next = 1;
    for &e in &eps {
        let f = &mut rk.feats[e];
        let (last, why) = if double == Some(e) {
            (next + 1, "as long as two of the others, with a chapter where the second begins")
        } else {
            (next, "a run of playlists of about the same length")
        };
        let which = if last > next { format!("episodes {next} and {last}") } else { format!("episode {next}") };
        f.c.note("episode", 0.0, Flag::EPISODE, format!("{which} of {total}: {why}"));
        r.episodes.push(Episode {
            index: count(next),
            last: count(last),
            playlist: f.c.playlist_num,
            duration: f.c.distinct,
            chapters: chapter_count(f),
        });
        next = last + 1;
    }
    if let Some(pa) = play_all {
        let f = &mut rk.feats[pa];
        r.play_all = Some(f.c.playlist_num);
        f.c.note("playAll", 0.0, Flag::PLAY_ALL, format!("plays the {total} episodes one after another"));
    }
}

/// Those that don't share their video. Playlists that overlap each other a lot are cuts of one thing (or the same
/// episode with another audio set), not episodes: the lowest numbered is kept. Each segment remembers the
/// episode that has it, so this costs the segments, not the pairs of playlists.
fn apart(rk: &Rk, mut best: Vec<usize>) -> Vec<usize> {
    best.sort_by_key(|&i| rk.feats[i].c.playlist_num);
    let mut eps: Vec<usize> = Vec::new();
    let mut owner: FxMap<SegKey, usize> = FxMap::default();
    for &fi in &best {
        let f = &rk.feats[fi];
        let mut shared: HashMap<usize, usize> = HashMap::new();
        let mut dup = false;
        for k in &f.keys {
            if let Some(&e) = owner.get(k) {
                let s = shared.entry(e).or_default();
                *s += 1;
                if *s * 2 > f.set.len().min(rk.feats[e].set.len()) {
                    dup = true;
                    break;
                }
            }
        }
        if !dup {
            eps.push(fi);
            for k in &f.keys {
                owner.entry(*k).or_insert(fi);
            }
        }
    }
    eps
}

/// An episode as long as two, and the others of the usual length: at least two, each within a twentieth of half of it, that
/// share no video with it. It has a chapter within half a minute of where its second half begins.
fn double_episode(rk: &Rk, pool: &[usize]) -> Option<(usize, Vec<usize>)> {
    let sound = |f: &Feat| f.eligible && f.video && !is_decoy(f) && !f.c.flags.has(Flag::DUPLICATE) && !f.seq.is_empty();
    let (long, f) = rk
        .feats
        .iter()
        .enumerate()
        .filter(|(_, f)| sound(f))
        .max_by(|(_, a), (_, b)| a.c.distinct.total_cmp(&b.c.distinct).then_with(|| b.c.playlist_num.cmp(&a.c.playlist_num)))?;
    let half = f.c.distinct / 2.0;
    if half < DOUBLE_HALF_SEC {
        return None;
    }
    let near = |x: f64| (x - half).abs() <= half * DOUBLE_TOLERANT;
    let others: Vec<usize> = pool.iter().copied().filter(|&i| i != long && near(rk.feats[i].c.distinct)).collect();
    let others: Vec<usize> =
        apart(rk, others).into_iter().filter(|&i| overlap(&rk.feats[i].set, &f.set) == 0 && !covers_clips(f, &rk.feats[i])).collect();
    let (first, last) = (others.first()?, others.last()?);
    if first == last {
        return None;
    }
    // The second half begins where one of the others would end.
    let usual = others.iter().map(|&i| rk.feats[i].c.distinct).sum::<f64>() / others.len() as f64;
    let begins = f.pl.chapters()?.iter().any(|c| (c.start - usual).abs() <= 30.0);
    begins.then_some((long, others))
}

/// How long a playlist's distinct segments spend in each clip.
pub(crate) fn clip_times(f: &Feat) -> BTreeMap<u32, f64> {
    let mut out = BTreeMap::new();
    for k in &f.keys {
        *out.entry(k.clip).or_insert(0.0) += k.dur();
    }
    out
}

/// Says `f` plays every clip of `e` for at least as long as `e` does: a play-all playlist often
/// names whole clips where an episode names a stretch of them.
fn covers_clips(f: &Feat, e: &Feat) -> bool {
    let (have, need) = (clip_times(f), clip_times(e));
    for (c, t) in &need {
        if have.get(c).copied().unwrap_or(0.0) < t * 0.9 {
            return false;
        }
    }
    !need.is_empty()
}

/// How many cuts of one film are reported. A film has two or three; more than this is something
/// else.
const MAX_EDITIONS: usize = 8;

/// Finds the cuts of a film that keeps several in playlists sharing most of their clips (seamless
/// branching: a theatrical and an extended cut differ in a few scenes kept in clips of their own).
/// An edition is a clean playlist that never goes back on the disc, is at least half as long as
/// the main one, has at least half its video in common with it by clip, and is not the same set of
/// segments.
pub(crate) fn detect_editions(r: &mut Ranking, rk: &mut Rk) {
    let Some(&mi) = r.main.and_then(|m| rk.by_num.get(&m)) else { return };
    let main = &rk.feats[mi];
    if !main.eligible || !main.video || main.c.distinct < MIN_FEATURE_SEC / 2.0 {
        return;
    }
    if main.c.flags.any(Flag::EPISODE | Flag::PLAY_ALL) {
        return;
    }
    let main_times = clip_times(main);
    let shared_with_main = |f: &Feat| -> f64 {
        let mut shared = 0.0;
        for (clip, t) in clip_times(f) {
            shared += t.min(main_times.get(&clip).copied().unwrap_or(0.0));
        }
        shared
    };
    let mut eds: Vec<usize> = Vec::new();
    let (mut more, mut looked) = (0, 0);
    for &fi in &rk.order {
        let f = &rk.feats[fi];
        if fi == mi || !f.eligible || !f.video || is_decoy(f) || f.back > 0 {
            continue;
        }
        let c = &f.c;
        if c.flags.any(Flag::DUPLICATE | Flag::EPISODE | Flag::PLAY_ALL) || f.set_hash == main.set_hash {
            continue;
        }
        if c.distinct < main.c.distinct * 0.5 || c.distinct > main.c.distinct * 2.0 {
            continue;
        }
        looked += 1;
        if looked > 256 {
            break;
        }
        if shared_with_main(f) < 0.5 * c.distinct.min(main.c.distinct) {
            continue;
        }
        if eds.len() >= MAX_EDITIONS - 1 {
            more += 1;
            continue;
        }
        eds.push(fi);
    }
    if eds.is_empty() {
        return;
    }
    eds.push(mi);
    eds.sort_by(|&a, &b| {
        let (a, b) = (&rk.feats[a].c, &rk.feats[b].c);
        b.distinct.partial_cmp(&a.distinct).unwrap_or(Ordering::Equal).then_with(|| a.playlist_num.cmp(&b.playlist_num))
    });
    let mut users: FxMap<SegKey, i32> = FxMap::default();
    for &fi in &eds {
        for k in &rk.feats[fi].keys {
            *users.entry(*k).or_default() += 1;
        }
    }
    let total = eds.len();
    let mut editions = Vec::with_capacity(total);
    for (i, &fi) in eds.iter().enumerate() {
        let f = &rk.feats[fi];
        let mut e = Edition {
            playlist: f.c.playlist_num,
            duration: f.c.distinct,
            chapters: chapter_count(f),
            main: fi == mi,
            by_program: f.nav > 0,
            label: "cut".into(),
            ..Default::default()
        };
        if i == 0 {
            e.label = "longest cut".into();
        } else if i == total - 1 {
            e.label = "shortest cut".into();
        }
        e.shared = shared_with_main(f);
        for k in &f.keys {
            if users[k] == 1 {
                e.own += k.dur();
            }
        }
        editions.push(e);
    }
    for (&fi, e) in eds.iter().zip(&editions) {
        rk.feats[fi].c.note(
            "edition",
            0.0,
            Flag::EDITION,
            format!("one of {total} cuts of the same film that share most of their clips ({})", e.label),
        );
    }
    r.editions = editions;
    if more > 0 {
        r.warnings.push(format!(
            "{more} more playlists look like further cuts of the main film and were not listed: a film has two or three cuts, so these are more likely decoys that leave clips out, which only the disc's program can tell from a real cut."
        ));
    }
}

fn push_part(r: &mut Ranking, f: &Feat, first: usize, last: usize, episode: Option<i32>) {
    let mut p =
        Part { index: count(r.play_all_parts.len() + 1), first_item: count(first), last_item: count(last), episode, ..Default::default() };
    for (i, it) in f.pl.items.iter().enumerate().take(last + 1) {
        let d = it.duration();
        if i < first {
            p.start += d;
        } else {
            p.duration += d;
        }
    }
    r.play_all_parts.push(p);
}

/// Says where the parts of a play-all playlist begin. With per-episode playlists, each episode is
/// found in it by its first clip. Without, a long main playlist made of three or more whole clips
/// of even, episode-like length whose clocks each start afresh is offered as a guess.
pub(crate) fn split_play_all(r: &mut Ranking, rk: &Rk) {
    if !r.episodes.is_empty()
        && let Some(all) = rk.get(r.play_all)
    {
        let pl = &all.pl;
        let mut at: HashMap<&str, usize> = HashMap::new();
        for (i, it) in pl.items.iter().enumerate() {
            at.entry(it.clip.as_str()).or_insert(i);
        }
        let mut cuts: Vec<(usize, i32)> = Vec::new();
        let eps: Vec<i32> = r.episodes.iter().map(|e| e.playlist).collect();
        for ep in eps {
            let Some(f) = rk.get(ep) else { continue };
            let Some(k) = f.seq.first() else { continue };
            if let Some(&i) = at.get(rk.names[k.clip as usize]) {
                cuts.push((i, ep));
            }
        }
        cuts.sort_by_key(|c| c.0);
        for (i, &(item, ep)) in cuts.iter().enumerate() {
            if i > 0 && item == cuts[i - 1].0 {
                continue;
            }
            let mut last = pl.items.len().saturating_sub(1);
            for c in &cuts[i + 1..] {
                if c.0 > item {
                    last = c.0 - 1;
                    break;
                }
            }
            push_part(r, all, item, last, Some(ep));
        }
        return;
    }
    let Some(main) = rk.get(r.main) else { return };
    if !r.episodes.is_empty() || !r.editions.is_empty() || !main.eligible || !main.video {
        return;
    }
    let pl = &main.pl;
    let n = pl.items.len();
    if !(3..=64).contains(&n) || main.carry > 0 || main.back > 0 || main.set.len() != n || main.c.clips as usize != n {
        return;
    }
    let durs: Vec<f64> = pl.items.iter().map(|it| it.duration()).collect();
    let mut sorted = durs.clone();
    sorted.sort_by(f64::total_cmp);
    let med = sorted[n / 2];
    if sorted[0] < MIN_EPISODE_SEC
        || sorted[n - 1] > MAX_EPISODE_SEC
        || sorted[0] < med * (1.0 - EPISODE_TOLERANT)
        || sorted[n - 1] > med * (1.0 + EPISODE_TOLERANT)
    {
        return;
    }
    for i in 0..n {
        push_part(r, main, i, i, None);
    }
    r.warnings.push(format!(
        "Playlist {:05} is {n} whole clips of about {} each, with nothing carrying on from one to the next: it may be {n} episodes played together rather than one film. Its parts are listed.",
        pl.number,
        fmt_dur(med)
    ));
}

/// Gives every playlist a class: the main one, episodes, decoys, then extras by length.
pub(crate) fn classify(r: &mut Ranking, rk: &mut Rk) {
    let main_times = rk.get(r.main).map(clip_times);
    let main_set: Option<FxSet<SegKey>> = rk.get(r.main).map(|m| m.set.clone());
    for oi in 0..rk.order.len() {
        let fi = rk.order[oi];
        let (menu, decoy) = (is_menu(&rk.feats[fi]), is_decoy(&rk.feats[fi]));
        let f = &rk.feats[fi];
        let alt = match (&main_times, &main_set) {
            (Some(mt), Some(ms)) => !f.set.is_empty() && f.c.distinct >= MIN_FEATURE_SEC / 2.0 && shares_most(f, ms, mt),
            _ => false,
        };
        let c = &mut rk.feats[fi].c;
        if r.main == Some(c.playlist_num) {
            c.class = CLASS_MAIN.into();
        } else if c.flags.has(Flag::PLAY_ALL) {
            c.class = CLASS_PLAY_ALL.into();
        } else if c.flags.has(Flag::EPISODE) {
            c.class = CLASS_EPISODE.into();
        } else if menu {
            c.class = CLASS_MENU.into();
            c.flags |= Flag::MENU;
            let msg = "it carries menu graphics over little video of its own: a menu's background";
            c.reasons.push(msg.into());
            c.evidence.push(Evidence { signal: "menu".into(), points: 0.0, detail: msg.into() });
        } else if decoy {
            c.class = CLASS_DECOY.into();
            c.flags |= Flag::DECOY;
            r.decoys.push(c.playlist_num);
        } else if c.flags.has(Flag::DUPLICATE) {
            c.class = CLASS_DUPLICATE.into();
        } else if c.flags.has(Flag::EDITION) {
            c.class = CLASS_ALTERNATE.into();
            c.flags |= Flag::ALTERNATE;
        } else if alt {
            c.class = CLASS_ALTERNATE.into();
            c.flags |= Flag::ALTERNATE;
            let msg = format!("mostly the same video as playlist {:05}: another cut of it", r.main.unwrap_or_default());
            c.reasons.push(msg.clone());
            c.evidence.push(Evidence { signal: "alternate".into(), points: 0.0, detail: msg });
        } else if c.flags.has(Flag::INTRO) && c.duration < TRAILER_SEC {
            c.class = CLASS_INTRO.into();
        } else if c.duration < STUB_SEC {
            c.class = CLASS_STUB.into();
        } else if c.duration < TRAILER_SEC {
            c.class = CLASS_TRAILER.into();
        } else if c.duration < FEATURETTE_SEC {
            c.class = CLASS_FEATURETTE.into();
        } else {
            c.class = CLASS_EXTRA.into();
        }
    }
    r.decoys.sort_unstable();
    if let Some(&i) = r.main.and_then(|m| rk.by_num.get(&m)) {
        rk.feats[i].c.reasons.push("picked as the main playlist: the highest score among the readable ones".into());
    }
}

/// Says at least six tenths of `f`'s segments are main's.
fn shares_most(f: &Feat, main_set: &FxSet<SegKey>, main_times: &BTreeMap<u32, f64>) -> bool {
    // Cheap test first: a playlist with no clip of main's shares nothing.
    let any = f.keys.iter().any(|k| main_times.contains_key(&k.clip));
    any && crate::heuristics::overlap(&f.set, main_set) * 10 >= f.set.len() * 6
}

/// Writes the disc-wide warnings.
pub(crate) fn warn(r: &mut Ranking, rk: &Rk) {
    let Some(main) = rk.cand(r.main) else {
        r.warnings
            .push("No playlist reads as a whole film: each one names a clip that's missing or empty, or runs past a clip's end.".into());
        return;
    };
    let n = r.decoys.len();
    if n > 0 {
        let mut kind = "Decoy playlists like these are a structure-protection pattern or a damaged copy.".to_string();
        if rk.feats.len() >= 50 {
            kind = format!("{} playlists with {n} decoys is the layout of playlist obfuscation (as on some retail discs).", rk.feats.len());
        }
        r.warnings.push(format!(
            "This disc has {}; picked playlist {:05} because {}. {kind} Nothing is decrypted: the decoys are only skipped.",
            plural_word(n, "decoy playlist", "decoy playlists"),
            main.playlist_num,
            main_because(main)
        ));
    }
    if main.flags.has(Flag::AMBIGUOUS) {
        r.warnings.push(format!(
            "Playlist {:05} is one of {} that play the same segments in different orders, and nothing on the disc that can be read without running it says which order is the film's. The lowest-numbered of the best was picked; the disc's own menu is the surer guide.",
            main.playlist_num, main.cluster_size
        ));
    }
    if let Some(rival) = rival(r, rk)
        && main.score - rival.score < 5.0
    {
        r.warnings.push(format!(
            "Close call: playlist {:05} scores {:.1} against playlist {:05}'s {:.1}. The disc's own menu is the surer guide.",
            main.playlist_num, main.score, rival.playlist_num, rival.score
        ));
    }
    if main.flags.has(Flag::OUT_OF_RANGE) {
        r.warnings.push(format!(
            "The main playlist ({:05}) has play items outside their clip's time base: the copy may be incomplete or damaged.",
            main.playlist_num
        ));
    }
    if main.flags.has(Flag::TRUNCATED) {
        r.warnings.push(format!(
            "The main playlist ({:05}) plays clips whose stream files are shorter than their clip information says: the copy was cut short, and it will stop early.",
            main.playlist_num
        ));
    }
    if r.editions.len() > 1 {
        let list: Vec<String> = r.editions.iter().map(|e| format!("{:05} ({})", e.playlist, fmt_dur(e.duration))).collect();
        r.warnings.push(format!("This film has {} cuts that share most of their clips: {}.", r.editions.len(), list.join(", ")));
    }
    if !r.episodes.is_empty() {
        let mut s = format!("Looks like a TV disc: {}", plural_word(r.episodes.len(), "episode", "episodes"));
        if let Some(all) = r.play_all {
            let _ = write!(s, ", with playlist {all:05} playing them all");
        }
        r.warnings.push(s + ".");
    }
}

/// The best-scored playlist that is a different thing from the main one: not a copy, a shuffle or
/// another cut of it, not a decoy, and not one of its episodes. `None` when there is none.
fn rival<'a>(r: &Ranking, rk: &'a Rk) -> Option<&'a Candidate> {
    let mf = rk.get(r.main)?;
    let main = &mf.c;
    for &fi in &rk.order {
        let f = &rk.feats[fi];
        let c = &f.c;
        if c.playlist_num == main.playlist_num || !f.eligible || f.video != mf.video {
            continue;
        }
        if c.flags.any(
            Flag::DECOY | Flag::DUPLICATE | Flag::SHUFFLED | Flag::EDITION | Flag::ALTERNATE | Flag::EPISODE | Flag::PLAY_ALL | Flag::INTRO,
        ) || is_decoy(f)
        {
            continue;
        }
        if c.cluster_size > 1 && c.cluster == main.cluster {
            continue;
        }
        if !f.set.is_empty() && overlap(&mf.set, &f.set) * 10 >= f.set.len() * 9 {
            continue; // a stretch of the main playlist
        }
        return Some(c);
    }
    None
}

/// The pick's confidence and the sentences that explain it.
struct Why {
    conf: f64,
    why: Vec<String>,
}

impl Why {
    fn say(&mut self, delta: f64, msg: String) {
        self.conf += delta;
        self.why.push(msg);
    }
}

/// Says how sure the pick is, and why, from the evidence that decided it and the evidence that is
/// missing.
pub(crate) fn confidence(r: &mut Ranking, rk: &Rk) {
    let Some(main) = rk.cand(r.main) else {
        r.confidence = 0.0;
        r.confidence_label = "low".into();
        r.why = vec!["No playlist can be read as a feature.".into()];
        return;
    };
    let f = rk.get(r.main);
    let mut w = Why { conf: 0.5, why: Vec::new() };
    if main.flags.has(Flag::FIRST_PLAY) && r.program.certain.contains(&main.playlist_num) {
        w.say(0.25, "The disc's program plays it when the disc is put in, whatever the player's state.".into());
    } else if main.flags.has(Flag::FIRST_PLAY) {
        w.say(0.2, "The disc's first-play program leads to it.".into());
    } else if main.flags.has(Flag::TITLE_ONE) {
        w.say(0.2, "The program of title 1 plays it.".into());
    } else if main.flags.has(Flag::BDJ_TARGET) {
        w.say(0.12, "The disc's Java program names it (read from its class files, not run).".into());
    } else if main.flags.has(Flag::MENU_TARGET) {
        w.say(0.1, "A title's program plays it.".into());
    } else if r.program.kind == "bdj" {
        w.say(-0.1, "The disc is driven by a Java program that names no playlist that can be read without running it, so only the structure speaks.".into());
    } else if r.program.kind == "none" {
        w.say(-0.02, "The copy has no disc program, so only the structure speaks.".into());
    } else {
        w.say(-0.05, "The disc's program does not lead to it in a way that can be read without running it.".into());
    }
    match rival(r, rk) {
        None => w.say(
            0.2,
            format!(
                "It has {} of distinct video, and no other readable playlist is a different film or programme.",
                fmt_dur(main.distinct)
            ),
        ),
        Some(rv) if main.score - rv.score >= 15.0 => w.say(
            0.2,
            format!(
                "It has {} of distinct video; the next different playlist ({:05}) scores {:.0} points less.",
                fmt_dur(main.distinct),
                rv.playlist_num,
                main.score - rv.score
            ),
        ),
        Some(rv) if main.score - rv.score >= 5.0 => {
            w.say(
                0.1,
                format!("It scores {:.0} points more than the next different playlist ({:05}).", main.score - rv.score, rv.playlist_num),
            );
        }
        Some(rv) => {
            w.say(-0.15, format!("Playlist {:05} scores within {:.1} points of it: a close call.", rv.playlist_num, main.score - rv.score))
        }
    }
    if let Some(f) = f {
        if main.flags.has(Flag::AMBIGUOUS) {
            w.say(
                -0.35,
                format!("{} playlists play the same segments in other orders that follow on just as well; which one is the film cannot be told from structure.", main.cluster_size - 1),
            );
        } else if main.cluster_size > 1 && f.joins > 0 && f.natural() >= 0.85 {
            w.say(
                0.12,
                format!(
                    "Of {} playlists with the same segments it is the one whose clips follow on from each other ({} of {} joins continue).",
                    main.cluster_size, f.cont, f.joins
                ),
            );
        } else if main.cluster_size > 1 && f.nav >= 2 {
            w.say(0.05, format!("Of {} playlists with the same segments it is the one the disc's program points at.", main.cluster_size));
        } else if main.cluster_size > 1 && f.joins > 0 {
            w.say(0.0, format!("Of {} playlists with the same segments it is in the most natural order, on weak evidence (clip numbers or positions only).", main.cluster_size));
            w.conf -= 0.1;
        } else if f.joins > 0 && f.back == 0 {
            w.say(0.05, format!("Its {} play items never go back on the disc.", f.pl.items.len()));
        } else if f.joins > 0 {
            w.say(-0.1, format!("{} of its {} joins go back on the disc.", f.back, f.joins));
        }
        if main.flags.any(Flag::OUT_OF_RANGE | Flag::TRUNCATED | Flag::MISSING_CLIP | Flag::ZERO_SIZE) || !f.eligible {
            w.say(-0.2, "Parts of it cannot play as written: clips are missing, cut short, or shorter than the playlist says.".into());
        }
    }
    if r.editions.len() > 1 {
        w.say(-0.05, format!("The film has {} cuts; this is the one picked, and the others are listed as editions.", r.editions.len()));
    }
    if r.episodes.len() > 1 {
        w.say(
            0.0,
            format!(
                "The disc looks like a TV disc with {} episodes; the main playlist is only the first choice among them.",
                r.episodes.len()
            ),
        );
    }
    if r.program.incomplete || r.program.unknown > 0 {
        w.say(-0.05, "Part of the disc's program could not be read statically (registers of unknown value, or more program than the reading follows).".into());
    }
    if let Some(so) = &r.second_opinion {
        if so.agrees_on_main {
            w.say(0.1, format!("{} picks the same feature.", so.source));
        } else if let Some(theirs) = so.main {
            if rk.cand(theirs).is_some_and(|t| t.cluster_size > 1 && t.cluster == main.cluster) {
                w.say(-0.05, format!("{} picks playlist {theirs:05}, which plays the same segments in another order.", so.source));
            } else {
                w.say(-0.2, format!("{} picks playlist {theirs:05} instead.", so.source));
            }
        }
    }
    let conf = w.conf.clamp(0.05, 0.99);
    r.confidence = (conf * 100.0).round() / 100.0;
    r.confidence_label = if r.confidence >= 0.75 {
        "high"
    } else if r.confidence >= 0.5 {
        "medium"
    } else {
        "low"
    }
    .into();
    r.why = w.why;
}

/// Lists where another reader of the disc differs.
pub(crate) fn compare_second_opinion(r: &mut Ranking, d: &Disc, rk: &Rk, so: Option<&SecondOpinion>) {
    let Some(so) = so else { return };
    let mut rep = SecondOpinionReport { source: so.source.clone(), main: so.main, ..Default::default() };
    let add = |rep: &mut SecondOpinionReport, x: Disagreement| {
        if rep.disagreements.len() >= 50 {
            rep.more += 1;
            return;
        }
        rep.disagreements.push(x);
    };
    if let (Some(theirs), Some(ours)) = (so.main, r.main) {
        let (mf, tf) = (rk.get(ours), rk.get(theirs));
        rep.agrees_on_main = theirs == ours || matches!((mf, tf), (Some(m), Some(t)) if !m.seq.is_empty() && m.seq == t.seq);
        if !rep.agrees_on_main {
            let mut note = String::new();
            if let Some(c) = rk.cand(theirs) {
                note = format!("this engine classes playlist {theirs:05} as {}", c.class);
                let fl = c.flags.to_string();
                if !fl.is_empty() {
                    note.push_str(&format!(" ({fl})"));
                }
            }
            add(
                &mut rep,
                Disagreement { playlist: None, field: "main".into(), ours: format!("{ours:05}"), theirs: format!("{theirs:05}"), note },
            );
        }
    }
    let mut seen: HashSet<i32> = HashSet::new();
    for (i, t) in so.titles.iter().enumerate() {
        if i >= 20000 {
            break;
        }
        seen.insert(t.playlist);
        let Some(pl) = d.playlists.get(&t.playlist) else {
            add(
                &mut rep,
                Disagreement {
                    playlist: Some(t.playlist),
                    field: "present".into(),
                    ours: "no".into(),
                    theirs: "yes".into(),
                    note: "this engine could not read the playlist".into(),
                },
            );
            continue;
        };
        let dur = d.playlist_duration(pl);
        if (dur - t.duration).abs() > 1.0 {
            add(
                &mut rep,
                Disagreement {
                    playlist: Some(t.playlist),
                    field: "duration".into(),
                    ours: format!("{dur:.1}s"),
                    theirs: format!("{:.1}s", t.duration),
                    note: String::new(),
                },
            );
        }
        let chs = pl.chapters().unwrap_or_default();
        if count(chs.len()) != t.chapters {
            add(
                &mut rep,
                Disagreement {
                    playlist: Some(t.playlist),
                    field: "chapters".into(),
                    ours: chs.len().to_string(),
                    theirs: t.chapters.to_string(),
                    note: String::new(),
                },
            );
        } else if t.chapter_starts.len() == chs.len() {
            for (k, c) in chs.iter().enumerate() {
                if (c.start - t.chapter_starts[k]).abs() > 1.0 {
                    add(
                        &mut rep,
                        Disagreement {
                            playlist: Some(t.playlist),
                            field: "chapterTimes".into(),
                            ours: format!("chapter {} at {:.1}s", k + 1, c.start),
                            theirs: format!("{:.1}s", t.chapter_starts[k]),
                            note: String::new(),
                        },
                    );
                    break;
                }
            }
        }
        let angles = pl.items.iter().map(|it| it.angles.len()).fold(1, usize::max);
        if t.angles > 0 && count(angles) != t.angles {
            add(
                &mut rep,
                Disagreement {
                    playlist: Some(t.playlist),
                    field: "angles".into(),
                    ours: angles.to_string(),
                    theirs: t.angles.to_string(),
                    note: String::new(),
                },
            );
        }
    }
    if let Some(main) = r.main
        && !so.titles.is_empty()
        && !seen.contains(&main)
    {
        add(
            &mut rep,
            Disagreement {
                playlist: Some(main),
                field: "present".into(),
                ours: "yes".into(),
                theirs: "no".into(),
                note: "the other reader left out the playlist this engine picked (it drops playlists it finds unusable or repeated)".into(),
            },
        );
    }
    let n = rep.disagreements.len() + usize::try_from(rep.more).unwrap_or(0);
    if n > 0 {
        r.warnings.push(format!(
            "{} reads this disc differently in {}; see the second opinion.",
            so.source,
            plural_word(n, "place", "places")
        ));
    }
    r.second_opinion = Some(rep);
}

/// Picks the strongest positive reasons for the main playlist.
fn main_because(c: &Candidate) -> String {
    let mut parts: Vec<String> = Vec::new();
    if c.flags.has(Flag::FIRST_PLAY) {
        parts.push("the disc's first play leads to it".into());
    } else if c.flags.has(Flag::TITLE_ONE) {
        parts.push("title 1 leads to it".into());
    } else if c.flags.has(Flag::BDJ_TARGET) {
        parts.push("the disc's Java program names it".into());
    }
    parts.push(format!("it has the most distinct video ({})", fmt_dur(c.distinct)));
    if !c.flags.any(Flag::SHUFFLED | Flag::REPEATS | Flag::OUT_OF_RANGE) {
        parts.push("it plays its clips in a natural order with nothing repeated or out of range".into());
    }
    parts.join(", ")
}

impl Ranking {
    /// Words a ranking for people: the pick, how sure it is and why, the top candidates with their
    /// reasons, and the warnings.
    pub fn explain(&self) -> String {
        if self.candidates.is_empty() {
            return "No playlist to rank.".into();
        }
        let mut b = String::new();
        if let Some(main) = self.main {
            let _ = writeln!(b, "Main playlist: {main:05}");
            let _ = writeln!(b, "Confidence: {} ({:.2})", self.confidence_label, self.confidence);
        } else {
            b.push_str("Main playlist: none\n");
        }
        for w in &self.why {
            let _ = writeln!(b, "Why: {w}");
        }
        for w in &self.warnings {
            let _ = writeln!(b, "Warning: {w}");
        }
        if !self.editions.is_empty() {
            let list: Vec<String> =
                self.editions.iter().map(|e| format!("{:05} {} ({})", e.playlist, fmt_dur(e.duration), e.label)).collect();
            let _ = writeln!(b, "Editions: {}", list.join(", "));
        }
        if !self.episodes.is_empty() {
            let list: Vec<String> = self.episodes.iter().map(|e| format!("{:05}", e.playlist)).collect();
            let _ = writeln!(b, "Episodes in order: {}", list.join(", "));
        }
        if !self.play_all_parts.is_empty() {
            let list: Vec<String> = self.play_all_parts.iter().map(|p| fmt_dur(p.start)).collect();
            let _ = writeln!(b, "Play-all parts start at: {}", list.join(", "));
        }
        if !self.chapters.is_empty() {
            let _ = writeln!(b, "Chapters: {}", self.chapters.len());
        }
        for (i, c) in self.candidates.iter().enumerate() {
            if i >= 10 {
                let _ = writeln!(b, "... and {} more", self.candidates.len() - i);
                break;
            }
            let _ =
                write!(b, "{:2}. playlist {:05} {} score {:.1} [{}]", i + 1, c.playlist_num, fmt_dur(c.duration), round1(c.score), c.class);
            let fl = c.flags.to_string();
            if !fl.is_empty() {
                let _ = write!(b, " {{{fl}}}");
            }
            b.push('\n');
            for why in &c.reasons {
                let _ = writeln!(b, "      {why}");
            }
        }
        b
    }
}
