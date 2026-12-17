// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The HDMV virtual machine: the registers a Blu-ray player keeps and the interpreter for the
//! navigation commands in movie objects and menu buttons. Written from the public description of
//! the HDMV command set; it shares no code with other players.
//!
//! A command is 12 bytes: an operation word, a destination operand and a source operand. Operands
//! are immediate values or register numbers: a general-purpose register (0..4095) or, with the top
//! bit set, a player status register (0..127).

#![allow(clippy::collapsible_match)] // the guards read better inside the arms, as in the Go switch

use std::cell::Cell;
use std::fmt;
use std::sync::Arc;

use crate::mobj::Command;

/// Registers: 4096 general-purpose registers the disc may set freely, and 128 player status
/// registers (PSRs) that describe the player and the playback state, which the disc reads and the
/// player and SET_SYSTEM commands write.
#[derive(Clone)]
pub struct Registers {
    /// The general-purpose registers.
    pub gpr: Box<[u32; 4096]>,
    /// The player status registers.
    pub psr: [u32; 128],
    /// Returns a number in [0,1) for RND; tests and diagnostic tools set it to make a run
    /// repeatable. `None` uses the system generator.
    pub rand: Option<Arc<dyn Fn() -> f64 + Send + Sync>>,
}

impl Default for Registers {
    fn default() -> Self {
        Self { gpr: Box::new([0; 4096]), psr: [0; 128], rand: None }
    }
}

impl fmt::Debug for Registers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registers").field("psr", &&self.psr[..]).field("rand", &self.rand.is_some()).finish_non_exhaustive()
    }
}

/// Selected IG (menu) stream, 1-based.
pub const PSR_IG_STREAM: usize = 0;
/// Selected primary audio stream, 1-based (0xff = none chosen yet).
pub const PSR_AUDIO: usize = 1;
/// Bits 0..11: PG/text subtitle stream, 1-based (0xfff = none); bits 16..27: PiP subtitle stream;
/// bit 31: subtitles shown; bit 30: PiP subtitles shown.
pub const PSR_PG: usize = 2;
/// Selected angle, 1-based.
pub const PSR_ANGLE: usize = 3;
/// Current title, 1-based (0xffff while first play runs).
pub const PSR_TITLE: usize = 4;
/// Current chapter, 1-based (0xffff when unknown).
pub const PSR_CHAPTER: usize = 5;
/// Current playlist number.
pub const PSR_PLAYLIST: usize = 6;
/// Current play item.
pub const PSR_PLAY_ITEM: usize = 7;
/// Presentation time, 45 kHz.
pub const PSR_TIME: usize = 8;
/// Navigation timer, seconds.
pub const PSR_NAV_TIMER: usize = 9;
/// Selected button id (0xffff = none).
pub const PSR_BUTTON: usize = 10;
/// Current menu page id.
pub const PSR_PAGE: usize = 11;
/// User style number.
pub const PSR_STYLE: usize = 12;
/// Parental level (the viewer's age; 255 = no limit).
pub const PSR_PARENTAL: usize = 13;
/// Bits 0..7: secondary audio; bits 8..15: secondary video; bits 30, 31: shown.
pub const PSR_SECONDARY: usize = 14;
/// Player audio capability.
pub const PSR_AUDIO_CAP: usize = 15;
/// Preferred audio language, three letters packed.
pub const PSR_AUDIO_LANG: usize = 16;
/// Preferred subtitle language.
pub const PSR_PG_LANG: usize = 17;
/// Preferred menu language.
pub const PSR_MENU_LANG: usize = 18;
/// Country code.
pub const PSR_COUNTRY: usize = 19;
/// Region: 1 = A, 2 = B, 4 = C.
pub const PSR_REGION: usize = 20;
/// Bit 0: the user prefers 3D output.
pub const PSR_OUTPUT_PREF: usize = 21;
/// Bit 0: 3D output is on now.
pub const PSR_STEREO_STATUS: usize = 22;
/// The display's 3D abilities and width.
pub const PSR_DISPLAY_CAP: usize = 23;
/// 3D capability.
pub const PSR_3D_CAP: usize = 24;
/// Ultra HD capability.
pub const PSR_UHD_CAP: usize = 25;
/// Ultra HD display capability.
pub const PSR_UHD_DISPLAY_CAP: usize = 26;
/// HDR preference.
pub const PSR_HDR_PREF: usize = 27;
/// SDR conversion.
pub const PSR_SDR_CONV: usize = 28;
/// Bit 0: secondary video in HD; bit 1: 25 and 50 Hz video.
pub const PSR_VIDEO_CAP: usize = 29;
/// Text subtitle abilities.
pub const PSR_TEXT_CAP: usize = 30;
/// Player profile (bits 16..23) and version (bits 0..15).
pub const PSR_PROFILE: usize = 31;
/// Backup of the title, kept across a menu call.
pub const PSR_BACKUP_TITLE: usize = 36;
/// Backup of the chapter.
pub const PSR_BACKUP_CHAPTER: usize = 37;
/// Backup of the playlist.
pub const PSR_BACKUP_PLAYLIST: usize = 38;
/// Backup of the play item.
pub const PSR_BACKUP_ITEM: usize = 39;
/// Backup of the time.
pub const PSR_BACKUP_TIME: usize = 40;
/// Backup of the selected button.
pub const PSR_BACKUP_BUTTON: usize = 42;
/// Backup of the page.
pub const PSR_BACKUP_PAGE: usize = 43;
/// Backup of the style.
pub const PSR_BACKUP_STYLE: usize = 44;

/// Player profiles as PSR31 carries them. A disc's program reads this to decide what to offer: 3D,
/// BD-Live, secondary video. The first players.
pub const PROFILE_1V10: u32 = 0x0000_0100;
/// Bonus View: secondary streams and local storage.
pub const PROFILE_1V11: u32 = 0x0001_0110;
/// BD-Live: network access.
pub const PROFILE_2V20: u32 = 0x0003_0200;
/// Audio-only players.
pub const PROFILE_3V20: u32 = 0x0008_0200;
/// 3D.
pub const PROFILE_5V24: u32 = 0x0013_0240;
/// Ultra HD.
pub const PROFILE_6V30: u32 = 0x0000_0300;

/// The player's identity: languages, region, 3D.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegisterOptions {
    /// Three-letter code, e.g. `eng`.
    pub audio_lang: String,
    /// Three-letter code.
    pub subtitle_lang: String,
    /// Three-letter code.
    pub menu_lang: String,
    /// Two letters, e.g. `US`.
    pub country: String,
    /// 1 = A, 2 = B, 4 = C; 0 = A.
    pub region: i64,
    /// 0 = no limit.
    pub parental: i64,
    /// The display can show 3D.
    pub stereo_3d: bool,
    /// An Ultra HD player (for Ultra HD discs, which ask).
    pub uhd: bool,
}

impl Registers {
    /// Makes a player's register file for the options. Registers nobody has chosen yet start at the
    /// "none" values the format defines: a disc sees 0xff for the audio stream until a stream is
    /// selected, and its program can tell a first visit to a menu from a later one that way.
    pub fn new(o: &RegisterOptions) -> Self {
        let mut r = Self::default();
        r.psr[PSR_IG_STREAM] = 1;
        r.psr[PSR_AUDIO] = 0xff;
        r.psr[PSR_PG] = 0x0fff_0fff;
        r.psr[PSR_ANGLE] = 1;
        r.psr[PSR_TITLE] = 0xffff;
        r.psr[PSR_CHAPTER] = 0xffff;
        r.psr[PSR_BUTTON] = 0xffff;
        r.psr[PSR_STYLE] = 0xff;
        r.psr[PSR_SECONDARY] = 0xffff;
        r.psr[PSR_BACKUP_TITLE] = 0xffff;
        r.psr[PSR_BACKUP_CHAPTER] = 0xffff;
        r.psr[PSR_BACKUP_BUTTON] = 0xffff;
        r.psr[PSR_BACKUP_STYLE] = 0xff;
        r.psr[PSR_AUDIO_LANG] = pack_lang(or_default(&o.audio_lang, "eng"));
        r.psr[PSR_PG_LANG] = pack_lang(or_default(&o.subtitle_lang, "eng"));
        r.psr[PSR_MENU_LANG] = pack_lang(or_default(&o.menu_lang, "eng"));
        let mut c = or_default(&o.country, "US").as_bytes();
        if c.len() < 2 {
            c = b"US";
        }
        r.psr[PSR_COUNTRY] = u32::from(c[0]) << 8 | u32::from(c[1]);
        r.psr[PSR_REGION] = or_default_int(o.region, 1) as u32;
        r.psr[PSR_PARENTAL] = or_default_int(o.parental, 255) as u32;
        // Every disc audio format can be converted, so all count as surround-capable.
        r.psr[PSR_AUDIO_CAP] = 0xaaaa;
        r.psr[PSR_VIDEO_CAP] = 0x03;
        r.psr[PSR_TEXT_CAP] = 0x1ffff;
        r.psr[PSR_PROFILE] = PROFILE_2V20;
        for i in 48..=61 {
            r.psr[i] = 0xffff_ffff; // characteristic text: everything can be shown
        }
        if o.uhd {
            r.psr[PSR_UHD_CAP] = 0xffff_ffff;
            r.psr[PSR_UHD_DISPLAY_CAP] = 0xffff_ffff;
            r.psr[PSR_HDR_PREF] = 0xffff_ffff;
            r.psr[PSR_PROFILE] = PROFILE_6V30;
        } else if o.stereo_3d {
            r.psr[PSR_OUTPUT_PREF] = 1;
            r.psr[PSR_DISPLAY_CAP] = 0x0f;
            r.psr[PSR_3D_CAP] = 0xffff_ffff;
            r.psr[PSR_PROFILE] = PROFILE_5V24;
        }
        r
    }
}

pub(crate) fn pack_lang(s: &str) -> u32 {
    let b = s.as_bytes();
    if b.len() < 3 {
        return 0;
    }
    u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2])
}

fn or_default<'a>(s: &'a str, d: &'a str) -> &'a str {
    if s.is_empty() { d } else { s }
}

fn or_default_int(v: i64, d: i64) -> i64 {
    if v == 0 { d } else { v }
}

// ---------------------------------------------------------------- decoding

/// A command's group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    /// Branch commands: goto, jump, call, play.
    Branch,
    /// Compare commands: they skip the next command when false.
    Compare,
    /// Set commands: register arithmetic and SET_SYSTEM.
    Set,
    /// Group number 3, which the format leaves unused: it does nothing.
    Reserved,
}

/// A decoded command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instr {
    /// The command as stored.
    pub raw: Command,
    /// Its group.
    pub group: Group,
    /// Branch: 0 goto, 1 jump, 2 play; set: 0 set, 1 set system.
    pub sub: u32,
    /// The branch option, compare option or set option.
    pub opt: u32,
    /// How many operands it has (0..7; only 1 and 2 are shown).
    pub operands: u32,
    /// The destination is an immediate value.
    pub imm_dst: bool,
    /// The source is an immediate value.
    pub imm_src: bool,
    /// The destination operand.
    pub dst: u32,
    /// The source operand.
    pub src: u32,
}

/// Decodes a command.
pub fn decode(c: Command) -> Instr {
    let w = c.op;
    let group = match (w >> 27) & 3 {
        0 => Group::Branch,
        1 => Group::Compare,
        2 => Group::Set,
        _ => Group::Reserved,
    };
    let opt = match group {
        Group::Branch => (w >> 16) & 15,
        Group::Compare => (w >> 8) & 15,
        Group::Set => w & 31,
        Group::Reserved => 0,
    };
    Instr {
        raw: c,
        group,
        sub: (w >> 24) & 7,
        opt,
        operands: w >> 29,
        imm_dst: w & (1 << 23) != 0,
        imm_src: w & (1 << 22) != 0,
        dst: c.dst,
        src: c.src,
    }
}

impl Instr {
    /// The command's mnemonic.
    pub fn name(&self) -> String {
        match self.group {
            Group::Branch => match self.sub {
                0 => return pick(self.opt, &["NOP", "GOTO", "BREAK"]),
                1 => return pick(self.opt, &["JUMP_OBJECT", "JUMP_TITLE", "CALL_OBJECT", "CALL_TITLE", "RESUME"]),
                2 => {
                    return pick(self.opt, &["PLAY_PL", "PLAY_PL_PI", "PLAY_PL_PM", "TERMINATE_PL", "LINK_PI", "LINK_MK"]);
                }
                _ => {}
            },
            Group::Compare => return pick(self.opt, &["?", "BC", "EQ", "NE", "GE", "GT", "LE", "LT"]),
            Group::Set => match self.sub {
                0 => {
                    return pick(
                        self.opt,
                        &[
                            "?", "MOVE", "SWAP", "ADD", "SUB", "MUL", "DIV", "MOD", "RND", "AND", "OR", "XOR", "BITSET", "BITCLR", "SHL",
                            "SHR",
                        ],
                    );
                }
                1 => {
                    if self.opt == 0x10 {
                        return "SETSYSTEM_0x10".into();
                    }
                    return pick(
                        self.opt,
                        &[
                            "?",
                            "SET_STREAM",
                            "SET_NV_TIMER",
                            "SET_BUTTON_PAGE",
                            "ENABLE_BUTTON",
                            "DISABLE_BUTTON",
                            "SET_SEC_STREAM",
                            "POPUP_OFF",
                            "STILL_ON",
                            "STILL_OFF",
                            "SET_OUTPUT_MODE",
                            "SET_STREAM_SS",
                        ],
                    );
                }
                _ => {}
            },
            Group::Reserved => {}
        }
        format!("op{:08x}", self.raw.op)
    }
}

fn pick(i: u32, names: &[&str]) -> String {
    match names.get(i as usize) {
        Some(n) => (*n).to_string(),
        None => format!("?{i}"),
    }
}

fn operand(v: u32, imm: bool) -> String {
    if imm {
        return v.to_string();
    }
    if v & 0x8000_0000 != 0 {
        return format!("PSR{}", v & 0x7f);
    }
    format!("GPR{}", v & 0xfff)
}

impl fmt::Display for Instr {
    /// A readable form, e.g. `EQ GPR4094, 3`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = self.name();
        match self.operands {
            1 => {
                s.push(' ');
                s.push_str(&operand(self.dst, self.imm_dst));
            }
            2 => {
                s.push(' ');
                s.push_str(&operand(self.dst, self.imm_dst));
                s.push_str(", ");
                s.push_str(&operand(self.src, self.imm_src));
            }
            _ => {}
        }
        f.write_str(&s)
    }
}

// ---------------------------------------------------------------- running

/// Why a run of commands stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ResultKind {
    /// Ran off the end (or BREAK).
    #[default]
    End,
    /// Run another movie object.
    JumpObject,
    /// Go to a title (0 = top menu, 0xffff = first play).
    JumpTitle,
    /// Run another movie object, resuming here after.
    CallObject,
    /// A title, resuming here after.
    CallTitle,
    /// Back to what was suspended by a call.
    Resume,
    /// Play a playlist (`playlist`; `item` or `mark` when set).
    Play,
    /// Stop the playing playlist.
    Terminate,
    /// Jump within the playing playlist to a play item.
    LinkItem,
    /// Jump within the playing playlist to a mark.
    LinkMark,
    /// The run could not go on: see `err`.
    Error,
}

/// What a run of commands asks the player to do.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunResult {
    /// Why the run stopped.
    pub kind: ResultKind,
    /// JUMP/CALL_OBJECT.
    pub object: i64,
    /// JUMP/CALL_TITLE.
    pub title: i64,
    /// The playlist to play.
    pub playlist: i64,
    /// PLAY_PL_PI, LINK_PI; -1 otherwise.
    pub item: i64,
    /// PLAY_PL_PM, LINK_MK; -1 otherwise.
    pub mark: i64,
    /// The command after the one that stopped the run.
    pub pc: i64,
    /// The words of the error, for `ResultKind::Error`.
    pub err: Option<String>,
}

impl RunResult {
    fn new(kind: ResultKind, pc: i64) -> Self {
        Self { kind, pc, item: -1, mark: -1, ..Self::default() }
    }
}

/// Collects what SET_SYSTEM commands asked for during a run; the player applies them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Effects {
    /// SET_NV_TIMER asked for this timer.
    pub nav_timer: Option<NavTimer>,
    /// SET_BUTTON_PAGE asked for this.
    pub button_page: Option<ButtonPage>,
    /// Buttons ENABLE_BUTTON named.
    pub enable_button: Vec<u32>,
    /// Buttons DISABLE_BUTTON named.
    pub disable_button: Vec<u32>,
    /// POPUP_OFF ran.
    pub popup_off: bool,
    /// STILL_ON (`Some(true)`) or STILL_OFF (`Some(false)`) ran.
    pub still: Option<bool>,
    /// SET_OUTPUT_MODE asked for 3D (`Some(true)`) or 2D.
    pub output_mode_3d: Option<bool>,
    /// Audio, subtitle, IG or angle registers changed.
    pub stream_change: bool,
    /// SET_NV_TIMER with a time of 0 cancelled the timer.
    pub nav_timer_off: bool,
}

/// SET_NV_TIMER: run a movie object after some seconds (at most 300).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavTimer {
    /// How long.
    pub seconds: u32,
    /// The movie object to run.
    pub object: i64,
}

/// SET_BUTTON_PAGE: change the menu's page and/or button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ButtonPage {
    /// The button to select.
    pub button: u32,
    /// The page to show.
    pub page: u32,
    /// A button was named.
    pub set_button: bool,
    /// A page was named.
    pub set_page: bool,
    /// The page's transition effect is skipped.
    pub page_effect_off: bool,
}

/// Limits a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RunOptions {
    /// 0 = 1000000; a disc's program cannot loop for ever.
    pub max_steps: i64,
    /// The commands belong to a menu button, not a movie object. Some commands only mean something
    /// there (LINK, TERMINATE_PL, POPUP_OFF, stills), and changing the page ends the button's
    /// commands.
    pub button: bool,
}

impl Registers {
    /// Executes commands from `pc` until one changes the player's course, or the end. Compare
    /// commands that are false skip the next command.
    pub fn run(&mut self, cmds: &[Command], mut pc: i64, o: RunOptions, fx: Option<&mut Effects>) -> RunResult {
        let mut scratch = Effects::default();
        let fx = fx.unwrap_or(&mut scratch);
        let max = if o.max_steps <= 0 { 1_000_000 } else { o.max_steps };
        let end = cmds.len() as i64;
        let mut steps: i64 = 0;
        loop {
            if pc < 0 || pc >= end {
                return RunResult::new(ResultKind::End, pc);
            }
            if steps > max {
                let mut r = RunResult::new(ResultKind::Error, pc);
                r.item = 0;
                r.mark = 0;
                r.err = Some(format!("the disc's program ran {max} commands without playing anything"));
                return r;
            }
            let in_ = decode(cmds[pc as usize]);
            let dst = self.fetch(&in_, in_.dst, in_.imm_dst);
            let src = self.fetch(&in_, in_.src, in_.imm_src);
            let mut next = pc + 1;
            match in_.group {
                Group::Branch => match in_.sub {
                    0 => match in_.opt {
                        1 => next = i64::from(dst),                       // GOTO
                        2 => return RunResult::new(ResultKind::End, end), // BREAK
                        _ => {}
                    },
                    1 => {
                        let mut r = RunResult::new(ResultKind::End, next);
                        match in_.opt {
                            0 => {
                                r.kind = ResultKind::JumpObject;
                                r.object = i64::from(dst);
                                return r;
                            }
                            1 => {
                                r.kind = ResultKind::JumpTitle;
                                r.title = i64::from(dst);
                                return r;
                            }
                            2 => {
                                r.kind = ResultKind::CallObject;
                                r.object = i64::from(dst);
                                return r;
                            }
                            3 => {
                                r.kind = ResultKind::CallTitle;
                                r.title = i64::from(dst);
                                return r;
                            }
                            4 => {
                                r.kind = ResultKind::Resume;
                                return r;
                            }
                            _ => {}
                        }
                    }
                    2 => {
                        let mut r = RunResult::new(ResultKind::Play, next);
                        r.playlist = i64::from(dst);
                        match in_.opt {
                            0 => return r,
                            1 => {
                                r.item = operand_index(src);
                                return r;
                            }
                            2 => {
                                r.mark = operand_index(src);
                                return r;
                            }
                            3 if o.button => return RunResult::new(ResultKind::Terminate, next),
                            4 if o.button => {
                                let mut r = RunResult::new(ResultKind::LinkItem, next);
                                r.item = operand_index(dst);
                                return r;
                            }
                            5 if o.button => {
                                let mut r = RunResult::new(ResultKind::LinkMark, next);
                                r.mark = operand_index(dst);
                                return r;
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                },
                Group::Compare => {
                    let ok = match in_.opt {
                        1 => dst & !src != 0, // a bit of the first operand that the second lacks
                        2 => dst == src,
                        3 => dst != src,
                        4 => dst >= src,
                        5 => dst > src,
                        6 => dst <= src,
                        7 => dst < src,
                        _ => true,
                    };
                    if !ok {
                        next = pc + 2;
                    }
                }
                Group::Set => match in_.sub {
                    0 => {
                        // The destination must be a register.
                        if !in_.imm_dst {
                            let v = match in_.opt {
                                1 => src,
                                2 => {
                                    // SWAP
                                    if !in_.imm_src {
                                        self.set(in_.src, dst);
                                    }
                                    src
                                }
                                // arithmetic saturates: a counter never wraps round
                                3 => saturate(u64::from(dst) + u64::from(src)),
                                4 => dst.saturating_sub(src),
                                5 => saturate(u64::from(dst) * u64::from(src)),
                                6 => dst.checked_div(src).unwrap_or(0xffff_ffff),
                                7 => dst.checked_rem(src).unwrap_or(0xffff_ffff),
                                8 => self.random(src),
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
                            self.set(in_.dst, v);
                        }
                    }
                    1 => {
                        self.set_system(in_.opt, dst, src, fx, o.button);
                        if o.button && in_.opt == 3 {
                            // Changing the page or button ends a button's commands.
                            return RunResult::new(ResultKind::End, end);
                        }
                    }
                    _ => {}
                },
                Group::Reserved => {}
            }
            pc = next;
            steps += 1;
        }
    }

    /// Resolves an operand. A register operand normally means the register's value, but the stream
    /// and button-page system commands keep the operand's flag bits and take only the numbers from
    /// general-purpose registers named in the low bits (that is how discs choose a chapter page or
    /// an audio track from a computed value).
    fn fetch(&self, in_: &Instr, v: u32, imm: bool) -> u32 {
        if imm {
            return v;
        }
        if in_.group == Group::Set && in_.sub == 1 {
            match in_.opt {
                // SET_STREAM, SET_SEC_STREAM, SET_STREAM_SS: two numbers, one per half
                1 | 6 | 11 => {
                    return (v & 0xf000_f000)
                        | ((self.gpr[((v >> 16) & 0xfff) as usize] & 0xfff) << 16)
                        | (self.gpr[(v & 0xfff) as usize] & 0xfff);
                }
                // SET_BUTTON_PAGE: one number
                3 => return (v & 0xc000_0000) | (self.gpr[(v & 0xfff) as usize] & 0x3fff_ffff),
                _ => {}
            }
        }
        self.get(v)
    }

    /// Reads an operand register. A reference with stray bits set is not a register, and reads as
    /// zero.
    pub fn get(&self, reference: u32) -> u32 {
        if reference & 0x8000_0000 != 0 {
            if reference & 0x7fff_ff80 != 0 {
                return 0;
            }
            return self.psr[(reference & 0x7f) as usize];
        }
        if reference & 0xffff_f000 != 0 {
            return 0;
        }
        self.gpr[reference as usize]
    }

    /// Writes a general-purpose register; player status registers can only change through
    /// SET_SYSTEM commands, so writes to them are ignored.
    pub fn set(&mut self, reference: u32, v: u32) {
        if reference & 0xffff_f000 != 0 {
            return;
        }
        self.gpr[reference as usize] = v;
    }

    /// RND: 1..n.
    pub(crate) fn random(&self, n: u32) -> u32 {
        if n == 0 {
            return 1;
        }
        if let Some(f) = &self.rand {
            return ((f() * f64::from(n)) as u32) % n + 1;
        }
        random_below(n) + 1
    }

    /// Writes the subtitle stream and whether subtitles show, leaving the picture-in-picture half
    /// of the register alone.
    pub(crate) fn set_pg(&mut self, stream: u32, shown: bool) {
        let mut v = (self.psr[PSR_PG] & !0x8000_0fff) | (stream & 0xfff);
        if shown {
            v |= 1 << 31;
        }
        self.psr[PSR_PG] = v;
    }

    /// Applies a SET_SYSTEM command: the registers it changes directly, and effects the player
    /// carries out.
    fn set_system(&mut self, opt: u32, dst: u32, src: u32, fx: &mut Effects, button: bool) {
        match opt {
            // SET_STREAM: dst = audio (bit 31 valid, bits 16..27) and PG (bit 15 valid, bits 0..11,
            // bit 14 shown); src = IG (bit 31 valid, bits 16..23) and angle (bit 15 valid, bits 0..7)
            1 => {
                self.set_streams(dst, src);
                if src & 0x8000 != 0 {
                    self.psr[PSR_ANGLE] = src & 0xff;
                }
                fx.stream_change = true;
            }
            // SET_NV_TIMER: dst = the movie object, src = seconds (0 cancels, at most 300)
            2 => {
                let (obj, secs) = (dst & 0xffff, src & 0xffff);
                if secs == 0 {
                    self.psr[PSR_NAV_TIMER] = 0;
                    fx.nav_timer = None;
                    fx.nav_timer_off = true;
                } else if secs <= 300 {
                    self.psr[PSR_NAV_TIMER] = secs;
                    fx.nav_timer = Some(NavTimer { seconds: secs, object: i64::from(obj) });
                    fx.nav_timer_off = false;
                }
            }
            // SET_BUTTON_PAGE: dst = button (bit 31 valid, bits 0..15); src = page (bit 31 valid,
            // bit 30 page effect off, bits 0..7)
            3 => {
                let mut bp = ButtonPage::default();
                if dst & 0x8000_0000 != 0 {
                    bp.set_button = true;
                    bp.button = dst & 0xffff;
                    self.psr[PSR_BUTTON] = bp.button;
                }
                if src & 0x8000_0000 != 0 {
                    bp.set_page = true;
                    bp.page = src & 0xff;
                    bp.page_effect_off = src & 0x4000_0000 != 0;
                    self.psr[PSR_PAGE] = bp.page;
                }
                fx.button_page = Some(bp);
            }
            4 => {
                if button {
                    fx.enable_button.push(dst);
                }
            }
            5 => {
                if button {
                    fx.disable_button.push(dst);
                }
            }
            // SET_SEC_STREAM: dst = secondary video (bit 31 valid, bits 0..7; bit 23 valid, bits
            // 16..19 size; bit 30 shown); src = secondary audio (bit 31 valid, bits 16..23; bit 30
            // shown), PiP subtitles (bit 15 valid, bits 0..11; bit 13 shown)
            6 => {
                let mut v = self.psr[PSR_SECONDARY];
                if dst & 0x8000_0000 != 0 {
                    v = (v & !0xff00) | ((dst & 0xff) << 8);
                }
                if dst & 0x0080_0000 != 0 {
                    v = (v & !0x0f00_0000) | (((dst >> 16) & 15) << 24);
                }
                if src & 0x8000_0000 != 0 {
                    v = (v & !0xff) | ((src >> 16) & 0xff);
                }
                v = (v & !0xc000_0000) | ((dst & 0x4000_0000) << 1) | (src & 0x4000_0000);
                self.psr[PSR_SECONDARY] = v;
                if src & 0x8000 != 0 {
                    self.psr[PSR_PG] = (self.psr[PSR_PG] & !0x0fff_0000) | ((src & 0xfff) << 16);
                }
                self.psr[PSR_PG] = (self.psr[PSR_PG] & !(1 << 30)) | ((src & 0x2000) << 17);
                fx.stream_change = true;
            }
            7 => {
                if button {
                    fx.popup_off = true;
                }
            }
            8 => {
                if button {
                    fx.still = Some(true);
                }
            }
            9 => {
                if button {
                    fx.still = Some(false);
                }
            }
            // SET_OUTPUT_MODE: dst bit 0 asks for 3D, which only a 3D player can do
            10 => {
                if self.psr[PSR_PROFILE] & PROFILE_5V24 != PROFILE_5V24 {
                    return;
                }
                let want = dst & 1 != 0;
                self.psr[PSR_STEREO_STATUS] = (self.psr[PSR_STEREO_STATUS] & !1) | u32::from(want);
                fx.output_mode_3d = Some(want);
            }
            // SET_STREAM_SS: as SET_STREAM, for 3D stream numbers, only during 3D output
            11 => {
                if self.psr[PSR_STEREO_STATUS] & 1 != 0 {
                    self.set_streams(dst, src);
                    fx.stream_change = true;
                }
            }
            0x10 => self.psr[103] = dst, // not documented; kept so a disc can read it back
            _ => {}
        }
    }

    /// The part SET_STREAM and SET_STREAM_SS share.
    fn set_streams(&mut self, dst: u32, src: u32) {
        if dst & 0x8000_0000 != 0 {
            self.psr[PSR_AUDIO] = (dst >> 16) & 0xfff;
        }
        if dst & 0x8000 != 0 {
            self.set_pg(dst & 0xfff, dst & 0x4000 != 0);
        }
        if src & 0x8000_0000 != 0 {
            self.psr[PSR_IG_STREAM] = (src >> 16) & 0xff;
        }
    }
}

/// A play item or mark number; a value with the top bit set means none was given.
fn operand_index(v: u32) -> i64 {
    if v >= 0x8000_0000 { -1 } else { i64::from(v) }
}

fn saturate(v: u64) -> u32 {
    u32::try_from(v).unwrap_or(0xffff_ffff)
}

fn shl1(n: u32) -> u32 {
    if n > 31 { 0 } else { 1 << n }
}

thread_local! {
    static RNG: Cell<u64> = const { Cell::new(0) };
}

/// A number in 0..n from the system generator (a small xorshift seeded from the clock): RND needs
/// no more than that.
fn random_below(n: u32) -> u32 {
    RNG.with(|s| {
        let mut x = s.get();
        if x == 0 {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
            let addr = std::ptr::from_ref(s) as usize as u64;
            x = (t ^ addr.rotate_left(32)) | 1;
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        s.set(x);
        let r = x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32;
        ((r * u64::from(n)) >> 32) as u32
    })
}
