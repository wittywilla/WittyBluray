// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A static reading of the disc's HDMV program: where the commands of a movie object lead (the
//! playlists they play, the objects and titles they jump or call to) without running them. The VM
//! in `vm` runs the program for real; this is what the playlist ranking uses, because it needs no
//! player state, follows every way a comparison could go, and always ends.
//!
//! It is an abstract interpretation with a budget. Each general register is known as a small set
//! of constants or as "anything". Commands are followed along every path the register values
//! allow: a comparison whose operands are known goes one way, any other goes both; GOTO through a
//! register goes to each value it may hold. Register values travel with JUMP_OBJECT, CALL_OBJECT
//! and title jumps into the object they enter, which is how "MOVE GPR7, 800" in one object and
//! "PLAY_PL GPR7" in another are joined. When a playlist has played, a menu may have written any
//! register, so from there on comparisons go both ways. Work is counted, and past the budget the
//! reading stops and says so.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::index::{IndexObject, ObjectKind};
use crate::mobj::MovieObject;
use crate::open::Disc;
use crate::vm::{Group, Instr, decode};

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &i32) -> bool {
    *n == 0
}

fn is_zero_usize(n: &usize) -> bool {
    *n == 0
}

fn is_empty<T>(v: &[T]) -> bool {
    v.is_empty()
}

/// One place a movie object's commands lead.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NavTarget {
    /// The movie object the command is in.
    pub object: usize,
    /// The command's index in it.
    pub pc: usize,
    /// PLAY_PL, PLAY_PL_PI, PLAY_PL_PM, JUMP_OBJECT, JUMP_TITLE, CALL_OBJECT, CALL_TITLE.
    pub op: String,
    /// The playlist, object or title; -1 when the operand is a register whose value can't be told
    /// statically.
    pub value: i32,
    /// PLAY_PL_PI's play item or PLAY_PL_PM's mark; -1 otherwise or when unknown.
    pub arg: i32,
    /// The operand is a register, and `value` is a constant the program put there.
    #[serde(default, skip_serializing_if = "is_false")]
    pub from_register: bool,
    /// How many values the register may hold at this command (each is listed as a target of its
    /// own); 0 or 1 for one.
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub alternatives: usize,
    /// The command is only reached past a comparison that the reading could not decide.
    #[serde(default, skip_serializing_if = "is_false")]
    pub conditional: bool,
    /// No path through the object's commands reaches this one. It is listed because a reading can
    /// be wrong, and never followed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub dead: bool,
}

impl NavTarget {
    /// Whether the target starts a playlist.
    pub fn is_play(&self) -> bool {
        matches!(self.op.as_str(), "PLAY_PL" | "PLAY_PL_PI" | "PLAY_PL_PM")
    }
}

/// Movie objects one reach visits.
pub(crate) const MAX_REACH_OBJECTS: usize = 512;
/// How deep JUMP/CALL_OBJECT and followed titles may nest in one reach. The walk follows them at once, so a
/// disc's chain of objects would otherwise set how deep the stack goes; past this the reach is incomplete.
pub(crate) const MAX_REACH_DEPTH: usize = 64;
/// Constants a register is tracked as, before it is "anything".
pub(crate) const MAX_ABS_VALUES: usize = 8;
/// Units of work one reach may spend: commands read and register pages merged.
pub(crate) const MAX_ABS_WORK: i64 = 1 << 20;
/// Targets one reach lists.
pub(crate) const MAX_ABS_TARGETS: usize = 1 << 16;

/// What is known of a register: one of a few constants, or anything.
#[derive(Debug, Clone, Copy)]
struct AbsVal {
    top: bool,
    n: u8,
    /// Sorted, distinct, the first `n` used.
    v: [u32; MAX_ABS_VALUES],
}

const ABS_TOP: AbsVal = AbsVal { top: true, n: 0, v: [0; MAX_ABS_VALUES] };
const ABS_ZERO: AbsVal = AbsVal { top: false, n: 1, v: [0; MAX_ABS_VALUES] };
const ABS_NONE: AbsVal = AbsVal { top: false, n: 0, v: [0; MAX_ABS_VALUES] };

impl AbsVal {
    fn constant(v: u32) -> Self {
        let mut a = ABS_ZERO;
        a.v[0] = v;
        a
    }

    fn vals(&self) -> &[u32] {
        &self.v[..usize::from(self.n)]
    }

    fn with(mut self, x: u32) -> Self {
        if self.top {
            return self;
        }
        let n = usize::from(self.n);
        let i = self.v[..n].partition_point(|&e| e < x);
        if i < n && self.v[i] == x {
            return self;
        }
        if n >= MAX_ABS_VALUES {
            return ABS_TOP;
        }
        self.v.copy_within(i..n, i + 1);
        self.v[i] = x;
        self.n += 1;
        self
    }

    fn join(mut self, b: &AbsVal) -> Self {
        if self.top || b.top {
            return ABS_TOP;
        }
        for &x in b.vals() {
            self = self.with(x);
        }
        self
    }

    fn equal(&self, b: &AbsVal) -> bool {
        self.top == b.top && self.vals() == b.vals()
    }
}

/// 64 general registers. States share pages: copying a state copies 64 pointers, and writing a register
/// copies its page only while another state holds it.
#[derive(Clone)]
struct RegPage {
    /// Which registers of the page have been written.
    has: u64,
    v: [AbsVal; 64],
}

/// The registers at one point of a program.
#[derive(Clone)]
struct AbsState {
    /// Every register not written on the way here.
    def: AbsVal,
    /// The 4,096 general registers; `None` = none written.
    pages: [Option<Rc<RegPage>>; 64],
    /// A playlist or a called object has run: a menu may have written anything.
    tainted: bool,
    /// Reached past an undecided comparison.
    cond: bool,
}

impl AbsState {
    fn new(def: AbsVal) -> Self {
        Self { def, pages: std::array::from_fn(|_| None), tainted: false, cond: false }
    }

    fn get(&self, reg: u32) -> AbsVal {
        if let Some(p) = &self.pages[(reg >> 6 & 63) as usize]
            && p.has & (1 << (reg & 63)) != 0
        {
            return p.v[(reg & 63) as usize];
        }
        self.def
    }

    /// The state with one register written. Its page is written in place unless another state holds it.
    fn set(mut self, reg: u32, v: AbsVal) -> AbsState {
        let page = self.pages[(reg >> 6 & 63) as usize].get_or_insert_with(|| Rc::new(RegPage { has: 0, v: [ABS_NONE; 64] }));
        let p = Rc::make_mut(page);
        p.has |= 1 << (reg & 63);
        p.v[(reg & 63) as usize] = v;
        self
    }

    /// Merges `b` into `self`, says whether `self` changed, and how many pages it had to go
    /// through (the cost of the merge).
    fn join(&mut self, b: &AbsState) -> (bool, i64) {
        let mut changed = false;
        let mut cost = 0;
        if b.tainted && !self.tainted {
            self.tainted = true;
            changed = true;
        }
        if b.cond && !self.cond {
            self.cond = true;
            changed = true;
        }
        let same_def = self.def.equal(&b.def);
        for i in 0..64 {
            let (sp, bp) = (&self.pages[i], &b.pages[i]);
            let same_page = match (sp, bp) {
                (None, None) => true,
                (Some(x), Some(y)) => Rc::ptr_eq(x, y),
                _ => false,
            };
            if same_page && (same_def || sp.is_none()) {
                continue; // the same page read against the same default
            }
            cost += 1;
            let has = sp.as_ref().map_or(0, |p| p.has) | bp.as_ref().map_or(0, |p| p.has);
            let mut np: Option<RegPage> = None;
            for j in 0..64u32 {
                if has & (1 << j) == 0 {
                    continue;
                }
                let reg = (i as u32) << 6 | j;
                let old = self.get(reg);
                let nv = old.join(&b.get(reg));
                let equal = nv.equal(&old);
                if equal && sp.as_ref().is_some_and(|p| p.has & (1 << j) != 0) {
                    continue;
                }
                if !equal {
                    changed = true;
                }
                let page = np.get_or_insert_with(|| sp.as_ref().map_or(RegPage { has: 0, v: [ABS_NONE; 64] }, |p| RegPage::clone(p)));
                page.has |= 1 << j;
                page.v[j as usize] = nv;
            }
            if let Some(p) = np {
                self.pages[i] = Some(Rc::new(p));
            }
        }
        if !same_def {
            let nd = self.def.join(&b.def);
            if !nd.equal(&self.def) {
                self.def = nd;
                changed = true;
            }
        }
        (changed, cost)
    }

    /// What an operand may be: an immediate, a general register, or a player register (which only
    /// a running player knows).
    fn operand_val(&self, v: u32, imm: bool) -> AbsVal {
        if imm {
            return AbsVal::constant(v);
        }
        if v & 0x8000_0000 != 0 {
            if v & 0x7fff_ff80 != 0 {
                return ABS_ZERO; // not a register: reads as zero
            }
            return ABS_TOP;
        }
        if v & 0xffff_f000 != 0 {
            return ABS_ZERO;
        }
        self.get(v)
    }
}

fn saturate(v: u64) -> u32 {
    u32::try_from(v).unwrap_or(0xffff_ffff)
}

fn shl1(n: u32) -> u32 {
    if n > 31 { 0 } else { 1 << n }
}

/// Applies a SET command to every pair of values; the result is "anything" when it is not a small
/// set.
fn abs_arith(opt: u32, a: &AbsVal, b: &AbsVal) -> AbsVal {
    if opt == 1 {
        return *b; // MOVE
    }
    if opt == 8 {
        // RND: 1..n, whatever the register held
        if !b.top && b.n == 1 && b.v[0] >= 1 && b.v[0] as usize <= MAX_ABS_VALUES {
            let mut out = ABS_NONE;
            for v in 1..=b.v[0] {
                out = out.with(v);
            }
            return out;
        }
        return ABS_TOP;
    }
    if a.top || b.top || usize::from(a.n) * usize::from(b.n) > 64 {
        return ABS_TOP;
    }
    let mut out = ABS_NONE;
    for &dst in a.vals() {
        for &src in b.vals() {
            let v = match opt {
                3 => saturate(u64::from(dst) + u64::from(src)),
                4 => dst.saturating_sub(src),
                5 => saturate(u64::from(dst) * u64::from(src)),
                6 => dst.checked_div(src).unwrap_or(0xffff_ffff),
                7 => dst.checked_rem(src).unwrap_or(0xffff_ffff),
                9 => dst & src,
                10 => dst | src,
                11 => dst ^ src,
                12 => dst | shl1(src),
                13 => dst & !shl1(src),
                14 => {
                    if src < 32 {
                        dst << src
                    } else {
                        0
                    }
                }
                15 => {
                    if src < 32 {
                        dst >> src
                    } else {
                        0
                    }
                }
                _ => dst,
            };
            out = out.with(v);
            if out.top {
                return ABS_TOP;
            }
        }
    }
    out
}

fn abs_compare(opt: u32, dst: u32, src: u32) -> bool {
    match opt {
        1 => dst & !src != 0,
        2 => dst == src,
        3 => dst != src,
        4 => dst >= src,
        5 => dst > src,
        6 => dst <= src,
        7 => dst < src,
        _ => true,
    }
}

/// A target found in an object, with the registers as they are when it is taken.
struct AbsEvent {
    t: NavTarget,
    st: AbsState,
}

fn pick(i: u32, names: &[&str]) -> String {
    match names.get(i as usize) {
        Some(n) => (*n).to_string(),
        None => format!("?{i}"),
    }
}

/// The states a reading of one object has reached, and what is still to be read.
///
/// Only a join point (a command more than one command can lead to) keeps the state it was reached with, to merge
/// the next one into and to tell when nothing changed. Any other command has one way in, so a newer state reaching
/// it holds everything an older one did: it replaces it, and is handed on to the next command, not copied.
struct Run<'a> {
    in_: Vec<Option<AbsState>>,
    join: Vec<bool>,
    reached: Vec<bool>,
    queued: Vec<bool>,
    heap: BinaryHeap<Reverse<usize>>,
    work: &'a mut i64,
}

impl Run<'_> {
    fn flow(&mut self, pc: usize, st: AbsState) {
        if pc >= self.in_.len() {
            return;
        }
        self.reached[pc] = true;
        match &mut self.in_[pc] {
            slot @ None => *slot = Some(st),
            slot if !self.join[pc] => *slot = Some(st),
            Some(cur) => {
                // Merging a page compares and may copy 64 registers: far more than reading a command.
                let (changed, pages) = cur.join(&st);
                *self.work -= 16 * pages;
                if !changed {
                    return;
                }
            }
        }
        if !self.queued[pc] {
            self.queued[pc] = true;
            self.heap.push(Reverse(pc));
        }
    }
}

/// Records the targets a branch command leads to. Returns the operand's values.
fn emit(
    events: &mut Vec<AbsEvent>,
    found: &mut HashMap<(usize, i32), usize>,
    index: usize,
    pc: usize,
    op: String,
    ins: &Instr,
    st: &AbsState,
) -> AbsVal {
    let vals = st.operand_val(ins.dst, ins.imm_dst);
    let mut arg = -1;
    if ins.sub == 2 && ins.opt > 0 {
        let a = st.operand_val(ins.src, ins.imm_src);
        if !a.top && a.n == 1 && a.v[0] < 0x8000_0000 {
            arg = a.v[0] as i32;
        }
    }
    let mut put = |value: i32, alt: usize| {
        let k = (pc, value);
        if let Some(&i) = found.get(&k) {
            events[i].st.join(st);
            events[i].t.conditional = events[i].t.conditional && st.cond;
            return;
        }
        if events.len() >= MAX_ABS_TARGETS {
            return;
        }
        found.insert(k, events.len());
        events.push(AbsEvent {
            t: NavTarget {
                object: index,
                pc,
                op: op.clone(),
                value,
                arg,
                from_register: !ins.imm_dst && value >= 0,
                alternatives: alt,
                conditional: st.cond,
                dead: false,
            },
            st: st.clone(),
        });
    };
    if vals.top {
        put(-1, 0);
        return vals;
    }
    let alt = if vals.n > 1 { usize::from(vals.n) } else { 0 };
    for &v in vals.vals() {
        if v > 0x7fff_ffff {
            put(-1, 0);
            continue;
        }
        put(v as i32, alt);
    }
    vals
}

/// The commands more than one command may lead to: the first (the entry, and any jump back to it), the targets of
/// GOTO, and the command after the one a comparison skips. A GOTO through a register may lead anywhere, so then
/// every command is one.
fn join_points(m: &MovieObject) -> Vec<bool> {
    let n = m.commands.len();
    let mut join = vec![false; n];
    if let Some(first) = join.first_mut() {
        *first = true;
    }
    for (pc, &c) in m.commands.iter().enumerate() {
        let ins = decode(c);
        match ins.group {
            Group::Branch if ins.sub == 0 && ins.opt == 1 => {
                if !ins.imm_dst {
                    return vec![true; n];
                }
                if let Some(j) = join.get_mut(ins.dst as usize) {
                    *j = true;
                }
            }
            Group::Compare => {
                if let Some(j) = join.get_mut(pc + 2) {
                    *j = true;
                }
            }
            _ => {}
        }
    }
    join
}

/// Reads one object from its first command with the given registers, to a fixed point or until
/// the work runs out. Events come in command order.
///
/// `passive` says a playlist can be told to write no register while it plays (it has no menu);
/// `None` means none can.
fn abs_run(m: &MovieObject, index: usize, entry: &AbsState, work: &mut i64, passive: Option<&dyn Fn(u32) -> bool>) -> (Vec<AbsEvent>, i32) {
    let n = m.commands.len();
    if n == 0 {
        return (Vec::new(), 0);
    }
    let mut events: Vec<AbsEvent> = Vec::new();
    let mut unknown_goto = 0;
    let mut found: HashMap<(usize, i32), usize> = HashMap::new();
    let mut run =
        Run { in_: vec![None; n], join: join_points(m), reached: vec![false; n], queued: vec![false; n], heap: BinaryHeap::new(), work };
    run.flow(0, entry.clone());
    while let Some(Reverse(pc)) = run.heap.pop() {
        run.queued[pc] = false;
        let st = if run.join[pc] { run.in_[pc].clone() } else { run.in_[pc].take() };
        let Some(st) = st else { continue };
        *run.work -= 1;
        if *run.work < 0 {
            break;
        }
        let ins = decode(m.commands[pc]);
        match ins.group {
            Group::Branch => match ins.sub {
                0 => match ins.opt {
                    1 => {
                        // GOTO
                        let to = st.operand_val(ins.dst, ins.imm_dst);
                        if to.top {
                            unknown_goto += 1;
                            continue;
                        }
                        for &v in to.vals() {
                            if (v as usize) < n {
                                run.flow(v as usize, st.clone());
                            }
                        }
                        continue;
                    }
                    2 => continue, // BREAK
                    _ => {}
                },
                1 => {
                    let op = pick(ins.opt, &["JUMP_OBJECT", "JUMP_TITLE", "CALL_OBJECT", "CALL_TITLE", "RESUME"]);
                    match ins.opt {
                        0 | 1 => {
                            emit(&mut events, &mut found, index, pc, op, &ins, &st);
                            continue; // a jump does not come back
                        }
                        2 | 3 => {
                            emit(&mut events, &mut found, index, pc, op, &ins, &st);
                            let mut after = st;
                            after.tainted = true; // what was called may have written anything
                            run.flow(pc + 1, after);
                            continue;
                        }
                        4 => continue, // RESUME leaves the object
                        _ => {}
                    }
                }
                2 if ins.opt <= 2 => {
                    let op = pick(ins.opt, &["PLAY_PL", "PLAY_PL_PI", "PLAY_PL_PM"]);
                    let played = emit(&mut events, &mut found, index, pc, op, &ins, &st);
                    let mut quiet = passive.is_some() && !played.top;
                    if let Some(p) = passive {
                        for &v in played.vals() {
                            quiet = quiet && p(v);
                        }
                    }
                    let mut after = st;
                    after.tainted |= !quiet;
                    run.flow(pc + 1, after);
                    continue;
                }
                _ => {}
            },
            Group::Compare => {
                let a = st.operand_val(ins.dst, ins.imm_dst);
                let b = st.operand_val(ins.src, ins.imm_src);
                let (mut yes, mut no) = (true, true);
                if !st.tainted && !a.top && !b.top && usize::from(a.n) * usize::from(b.n) <= 64 {
                    yes = false;
                    no = false;
                    for &x in a.vals() {
                        for &y in b.vals() {
                            if abs_compare(ins.opt, x, y) {
                                yes = true;
                            } else {
                                no = true;
                            }
                        }
                    }
                }
                let mut base = st;
                if yes && no {
                    base.cond = true;
                    let (mut t, mut f) = (base.clone(), base);
                    // What an equality settles is known on the side it holds.
                    if !ins.imm_dst && ins.dst < 4096 && ins.imm_src {
                        match ins.opt {
                            2 => t = t.set(ins.dst, AbsVal::constant(ins.src)),
                            3 => f = f.set(ins.dst, AbsVal::constant(ins.src)),
                            _ => {}
                        }
                    }
                    run.flow(pc + 1, t);
                    run.flow(pc + 2, f);
                } else if yes {
                    run.flow(pc + 1, base);
                } else if no {
                    run.flow(pc + 2, base);
                }
                continue;
            }
            Group::Set => {
                if ins.sub == 0 && !ins.imm_dst && ins.dst < 4096 && (1..=15).contains(&ins.opt) {
                    let a = st.get(ins.dst);
                    let b = st.operand_val(ins.src, ins.imm_src);
                    let mut next = st.set(ins.dst, abs_arith(ins.opt, &a, &b));
                    if ins.opt == 2 && !ins.imm_src && ins.src < 4096 {
                        // SWAP writes both
                        next = next.set(ins.src, a);
                    }
                    run.flow(pc + 1, next);
                    continue;
                }
            }
            Group::Reserved => {}
        }
        run.flow(pc + 1, st);
    }
    let reached_pc = run.reached;
    events.sort_by_key(|e| e.t.pc);
    // Commands no path reached are listed too, marked dead.
    if *work >= 0 {
        let mut reached = vec![false; n];
        for e in &events {
            reached[e.t.pc] = true;
        }
        for pc in 0..n {
            if reached_pc[pc] || reached[pc] || events.len() >= MAX_ABS_TARGETS {
                continue;
            }
            let ins = decode(m.commands[pc]);
            let mut op = String::new();
            if ins.group == Group::Branch {
                match ins.sub {
                    1 => op = pick(ins.opt, &["JUMP_OBJECT", "JUMP_TITLE", "CALL_OBJECT", "CALL_TITLE", ""]),
                    2 => op = pick(ins.opt, &["PLAY_PL", "PLAY_PL_PI", "PLAY_PL_PM", "", "", ""]),
                    _ => {}
                }
            }
            if op.is_empty() || op.starts_with('?') {
                continue;
            }
            let v = if ins.imm_dst && ins.dst <= 0x7fff_ffff { ins.dst as i32 } else { -1 };
            let arg = if ins.sub == 2 && ins.opt > 0 && ins.imm_src && ins.src < 0x8000_0000 { ins.src as i32 } else { -1 };
            events.push(AbsEvent {
                t: NavTarget { object: index, pc, op, value: v, arg, dead: true, ..Default::default() },
                st: AbsState::new(ABS_TOP),
            });
        }
        events.sort_by_key(|e| e.t.pc);
    }
    (events, unknown_goto)
}

/// Reads a movie object's commands by itself, knowing nothing of the registers on entry, and
/// lists every PLAY_PL, PLAY_PL_PI, PLAY_PL_PM, JUMP/CALL_OBJECT and JUMP/CALL_TITLE in command
/// order. A register operand gives one target for each constant the object's own commands may
/// have put there, and a target with `value` -1 when it cannot be told. Commands that no path
/// reaches are listed with `dead` set.
pub fn object_targets(m: &MovieObject, index: usize) -> Vec<NavTarget> {
    let mut work = MAX_ABS_WORK;
    let (events, _) = abs_run(m, index, &AbsState::new(ABS_TOP), &mut work, None);
    events.into_iter().map(|e| e.t).collect()
}

/// What an entry of the index leads to, read statically.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reach {
    /// In the order found, each once.
    pub playlists: Vec<i32>,
    /// The titles jumped or called to.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub titles: Vec<i32>,
    /// Movie objects visited.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub objects: Vec<usize>,
    /// Every target found.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub targets: Vec<NavTarget>,
    /// Targets whose operand is a register with no known value.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unknown: i32,
    /// The chain reaches a BD-J object, which can't be read statically.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bdj: bool,
    /// The playlists reached by commands that are not behind an undecided comparison and whose
    /// operand had one value: the ones the program plays whatever the player's state.
    #[serde(default, skip_serializing_if = "is_empty")]
    pub certain: Vec<i32>,
    /// The reading ran out of its budget of work or objects before it had followed everything.
    #[serde(default, skip_serializing_if = "is_false")]
    pub incomplete: bool,
}

/// What the registers are when a reach begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReachStart {
    /// Any register may hold anything.
    Unknown,
    /// The disc has just been put in: registers are zero.
    Zero,
}

/// One walk through the movie objects.
struct Walk<'a> {
    d: &'a Disc,
    follow_titles: bool,
    r: Reach,
    entries: HashMap<usize, AbsState>,
    seen_pl: HashSet<i32>,
    certain: HashSet<i32>,
    seen_title: HashSet<i32>,
    seen_target: HashSet<(usize, usize, i32)>,
    visits: usize,
    work: i64,
    depth: usize,
}

impl Walk<'_> {
    fn visit(&mut self, o: &IndexObject, st: &AbsState) {
        match o.kind {
            ObjectKind::Bdj => self.r.bdj = true,
            ObjectKind::Hdmv => self.walk(o.movie_object, st),
            ObjectKind::None => {}
        }
    }

    fn walk(&mut self, n: usize, st: &AbsState) {
        if self.depth >= MAX_REACH_DEPTH {
            self.r.incomplete = true;
            return;
        }
        self.depth += 1;
        self.walk_one(n, st);
        self.depth -= 1;
    }

    fn walk_one(&mut self, n: usize, st: &AbsState) {
        let d = self.d;
        if n >= d.movie_objects.len() {
            return;
        }
        match self.entries.get_mut(&n) {
            None => {
                if self.entries.len() >= MAX_REACH_OBJECTS {
                    self.r.incomplete = true;
                    return;
                }
                self.entries.insert(n, st.clone());
                self.r.objects.push(n);
            }
            Some(entry) => {
                if !entry.join(st).0 {
                    return; // already read with registers that cover these
                }
            }
        }
        self.visits += 1;
        if self.visits > 4 * MAX_REACH_OBJECTS || self.work < 0 {
            self.r.incomplete = true;
            return;
        }
        let passive = |p: u32| d.passive_playlist(p);
        let (events, unknown_goto) = abs_run(&d.movie_objects[n], n, &self.entries[&n], &mut self.work, Some(&passive));
        if self.work < 0 {
            self.r.incomplete = true;
        }
        self.r.unknown += unknown_goto;
        for e in events {
            let t = &e.t;
            if self.seen_target.insert((t.object, t.pc, t.value)) {
                if self.r.targets.len() < MAX_ABS_TARGETS {
                    self.r.targets.push(t.clone());
                }
                if t.value < 0 && !t.dead {
                    self.r.unknown += 1;
                }
            }
            if t.value < 0 || t.dead {
                continue;
            }
            match t.op.as_str() {
                "PLAY_PL" | "PLAY_PL_PI" | "PLAY_PL_PM" => {
                    if self.seen_pl.insert(t.value) {
                        self.r.playlists.push(t.value);
                    }
                    if !t.conditional && t.alternatives <= 1 && !e.st.cond && self.certain.insert(t.value) {
                        self.r.certain.push(t.value);
                    }
                }
                "JUMP_OBJECT" | "CALL_OBJECT" => self.walk(t.value as usize, &e.st),
                "JUMP_TITLE" | "CALL_TITLE" => {
                    if self.seen_title.insert(t.value) {
                        self.r.titles.push(t.value);
                    }
                    let titles = &d.index.titles;
                    if self.follow_titles && t.value >= 1 && (t.value as usize) <= titles.len() {
                        let o = titles[t.value as usize - 1].object.clone();
                        self.visit(&o, &e.st);
                    }
                }
                _ => {}
            }
        }
    }
}

impl Disc {
    /// Follows an index entry through the movie objects: their commands in command order, with
    /// JUMP/CALL_OBJECT followed at once (depth first, so the order of `playlists` is close to
    /// the order they would play). With `follow_titles`, JUMP/CALL_TITLE to a numbered title is
    /// followed too (never to the top menu or first play).
    pub fn static_reach(&self, o: &IndexObject, follow_titles: bool) -> Reach {
        self.static_reach_from(o, follow_titles, ReachStart::Unknown)
    }

    pub(crate) fn static_reach_from(&self, o: &IndexObject, follow_titles: bool, start: ReachStart) -> Reach {
        let mut work = MAX_ABS_WORK;
        self.static_reach_within(o, follow_titles, start, &mut work)
    }

    /// `static_reach_from` spending from a budget of work that the caller may share between
    /// several reaches.
    pub(crate) fn static_reach_within(&self, o: &IndexObject, follow_titles: bool, start: ReachStart, budget: &mut i64) -> Reach {
        if *budget <= 0 {
            return Reach { incomplete: true, ..Default::default() };
        }
        let had = (*budget).min(MAX_ABS_WORK);
        let mut w = Walk {
            d: self,
            follow_titles,
            r: Reach::default(),
            entries: HashMap::new(),
            seen_pl: HashSet::new(),
            certain: HashSet::new(),
            seen_title: HashSet::new(),
            seen_target: HashSet::new(),
            visits: 0,
            work: had,
            depth: 0,
        };
        let mut st = AbsState::new(ABS_TOP);
        if start == ReachStart::Zero {
            st.def = ABS_ZERO;
        }
        w.visit(o, &st);
        *budget -= had - w.work.max(0);
        w.r
    }

    /// `static_reach` from the index's first play, following title jumps, with the registers as
    /// they are when a disc is put in (all zero), so a program's "have I been here before" test
    /// goes the way it does on a first run.
    pub fn first_play_reach(&self) -> Reach {
        self.static_reach_from(&self.index.first_play, true, ReachStart::Zero)
    }

    /// `static_reach` from a title (1-based), following title jumps.
    pub fn title_reach(&self, n: usize) -> Reach {
        if n < 1 || n > self.index.titles.len() {
            return Reach::default();
        }
        self.static_reach(&self.index.titles[n - 1].object, true)
    }

    /// Says a playlist has no menu: no interactive graphics stream in any play item and no menu
    /// sub-path, so nothing a viewer does while it plays can run a command. A playlist the disc
    /// does not have plays nothing at all.
    fn passive_playlist(&self, n: u32) -> bool {
        let Some(pl) = i32::try_from(n).ok().and_then(|n| self.playlists.get(&n)) else { return true };
        if pl.items.iter().any(|it| !it.ig.is_empty()) {
            return false;
        }
        !pl.sub_paths.iter().any(|sp| sp.type_ == 3)
    }
}
