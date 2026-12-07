//! The title's lists of 16 x 16 screen tiles on a scene wider than 4096 pixels
//! (`LARP_DISPLAY_WIDE`, 5120x1440 for 32:9).
//!
//! The raster classification (CS_WriteRasterClassificationResults, b8f3f7979d6bbc50 and
//! 4e9b58cc637d9272) sorts the screen's tiles into the lists of their classes, one typed
//! buffer at table 0 +0x780, a tile a word: `x | y << 8 | class word << 16`, its x and y in
//! tiles. The programs that run over a list (the directional shadow's traces and cascades,
//! the RT shadows' tiled forms, the tiled lighting...) take their tile's first pixel from it
//! as `(w & 0xff) << 4` and `((w >> 8) & 0xff) << 4`. The console's widest scene is 3840
//! (240 tiles), so 8 bits are enough there; at 5120 a row has 320 tiles, and the tiles from
//! x 256 on are written as tile x - 256 of the next row: everything right of pixel 4096 is
//! left with what the lists' programs wrote there last (a vertical seam at x = 4096, the
//! sun's shadow and the tiled lighting cut off).
//!
//! With [`on`] (set by the runner for a wide output over 4096 pixels: its height is always
//! 1440, 90 rows of tiles) the word is `x | y << 9 | class word << 16`, x 9 bits (up to 7680
//! pixels) and y 7 (up to 2048): the class word keeps its 16 bits, which the lists' programs
//! read (bit 14 and others are set by the classification's writers). The console programs
//! that make and read the words have their fields changed in their code before it is
//! translated ([`patch`], from `NativeProgram::patched_code`, on every path that builds a
//! program's IR); our replacements of such programs (`shaders/replace/`, `tile_word.hlsli`)
//! are compiled a second time with `LARP_WIDE_TILES` and that form is loaded instead
//! (`larp-gpu` `shader_replace`). The shader cache keys each program whose code is changed on
//! the changes ([`crate::emit::rules_for`]), so a 16:9 run and a wide one never share its
//! translation.
//!
//! The sites, found in the code (not by hash: not every program of the title is known here):
//! - a reader: `buffer_load_format_x vW` through a descriptor loaded from table offset 0x780
//!   (`s_load_dwordx4 s[n:n+3], s[t:t+1], 0x780`), `v_readfirstlane_b32 sR, vW`, then both
//!   `s_bfe_u32 _, sR, 0x80000` (x) and `s_bfe_u32 _, sR, 0x80008` (y) before sR is written
//!   again: the literals become 0x90000 and 0x70009; or per lane, `v_bfe_u32 _, vW, 0, 8` and
//!   `v_bfe_u32 _, vW, 8, 8` (VOP3, inline constants), which become (0, 9) and (9, 7). Every
//!   reader of the lists among the saved programs has one of these two forms; a load with only
//!   one of x and y is left alone.
//! - a writer: `buffer_store_format_xyzw v[d:d+3]` through such a descriptor, `vd` the result
//!   of a `v_or3_b32` of a `v_lshlrev_b32 _, 8, _` and a `v_lshlrev_b32 _, 16, _` (and the
//!   x): the shift by 8 becomes one by 9.
//!
//! The scattering chain's ray tiles, the same wrap at 4096 (foliage and fog flicker from
//! x 4096 to 4607 on 32:9). CS_ClassifyRayTiles (690e2883f9dd25d8) runs a group of 8 x 4
//! threads over a half-resolution image, a tile 16 x 8 pixels of the scene, and appends each
//! tile to its lists as `x | y << 8 | f16(max t) << 16` (x and y in tiles); CS_SortRayTiles
//! (a1bf269d5b19f025, replaced) orders a list by the upper 16 bits and carries the word as it
//! is; CS_GatherRaymarchedLocalLightsClassified0 to 31 (one group a tile) take the tile's first
//! half-resolution pixel as `(w << 3) & 0x7f8` and `bfe(w, 8, 8) << 2`. At 5120 a half-resolution
//! row has 320 tiles: the tiles from scene x 4096 on are gathered as tile x - 256 of the next
//! row, and the right of the scene is left with stale light. With [`on`] (and
//! `LARP_WIDE_RAY_TILES` not `0`, [`ray_tiles`]) the word is
//! `x | y << 9 | (f32 bits of max t & 0xfffe0000)`, x 9 bits, y 8 (up to 2048 rows of 8): the
//! readers never read the upper bits (the word's register is written again right after) and
//! the sort's key stays the upper 16 bits, ordered as before by max t (sign, exponent and six
//! bits of mantissa, which is all the order needs: it is the order the tiles are run in). The
//! sites, every one a dword of the same size as the title's, so no offset moves:
//! - a ray-tile writer: `buffer_store_format_xyzw v[d:d+3]` whose `vd` is the result of a
//!   `v_or_b32` of a `v_lshl_or_b32 _, vY, 8, vX` (VOP3) and an SDWA
//!   `v_cvt_f16_f32 vF, vS dst_sel:WORD_1` (padded with zeros, no modifiers): the shift by 8
//!   becomes one by 9, the conversion `v_and_b32 vF, 0xfffe0000, vS` (VOP2 with its literal in
//!   the SDWA dword's place);
//! - a ray-tile reader: `buffer_load_format_x vW`, `v_readfirstlane_b32 sR, vW`, then
//!   `s_lshl_b32 sA, sR, 3`, `s_bfe_u32 _, sR, 0x80008` and `s_and_b32 _, sA, 0x7f8` before sR
//!   (or sA) is written again: the literals become 0x80009 and 0xff8. Only the 32 gathers read
//!   the words this way among the saved programs, and no other program reads them.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use crate::gfx10::{self, Encoding, Fields, Instruction, Operand};

static ON: AtomicBool = AtomicBool::new(false);

/// Makes the lists' words wide (or not) for the programs translated from now on. Called once
/// by the runner before any program is translated.
pub fn set(on: bool) {
    ON.store(on, Relaxed);
}

/// Whether the lists' words are wide in this run.
pub fn on() -> bool {
    ON.load(Relaxed)
}

/// Whether the scattering chain's ray tiles are made wide too when [`on`]: unless
/// `LARP_WIDE_RAY_TILES=0` (an A/B of the stock words, keyed in the cache by the sites).
pub fn ray_tiles() -> bool {
    static RAY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *RAY.get_or_init(|| std::env::var("LARP_WIDE_RAY_TILES").map_or(true, |v| v.trim() != "0"))
}

/// The table offset of the lists' typed buffer's descriptor.
const LIST_DESCRIPTOR: i32 = 0x780;
/// `s_bfe_u32` field literals (offset in bits 0-4, width in bits 16-22): the console's x and
/// y, and ours.
const X_FIELD: u32 = 0x0008_0000;
const Y_FIELD: u32 = 0x0008_0008;
const WIDE_X_FIELD: u32 = 0x0009_0000;
const WIDE_Y_FIELD: u32 = 0x0007_0009;
/// The ray tiles' x field after its shift by 3 (`s_and_b32` literal) and y field
/// (`s_bfe_u32` literal), the title's and ours; the mask of the f32 bits of max t that stand
/// for its f16 in a wide word; GFX10's VOP2 opcode of `v_and_b32`, and the literal operand code.
const RAY_X_MASK: u32 = 0x7f8;
const WIDE_RAY_X_MASK: u32 = 0xff8;
const RAY_Y_FIELD: u32 = 0x0008_0008;
const WIDE_RAY_Y_FIELD: u32 = 0x0008_0009;
const RAY_KEY_MASK: u32 = 0xfffe_0000;
const VOP2_AND_B32: u32 = 0x1b;
const LITERAL: u32 = 255;
/// Inline constant operand codes of 0, 3, 7, 8, 9 and 16.
const CONST_0: u8 = 128;
const CONST_3: u8 = 128 + 3;
const CONST_7: u8 = 128 + 7;
const CONST_8: u8 = 128 + 8;
const CONST_9: u8 = 128 + 9;
const CONST_16: u8 = 128 + 16;
/// How far after a load its readfirstlane and field reads, and before a store the words'
/// making, are looked for (the readers do it in the next few instructions; the writers make
/// the word before their loop over the classes).
const READ_WINDOW: usize = 24;
const WRITE_WINDOW: usize = 96;

/// One dword of the code changed: its byte offset, the title's word and ours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Site {
    pub at: usize,
    pub stock: u32,
    pub ours: u32,
}

/// The sites of `code` (a program's GFX10 code as stored) whatever [`on`] says; empty for a
/// program that neither makes nor reads the lists' words, or whose code does not decode.
pub fn sites(code: &[u8], wave64: bool) -> Vec<Site> {
    let Ok(insts) = gfx10::decode(code) else {
        return Vec::new();
    };
    let fields: Vec<Fields> = insts.iter().map(|i| i.fields(wave64)).collect();
    let mut out = Vec::new();
    // The descriptors loaded from the list's table offset, by first SGPR, as the code runs
    // in order (the sites are in straight-line stretches after the loads).
    let mut list_rsrc: Vec<bool> = vec![false; 128];
    for (n, (inst, f)) in insts.iter().zip(&fields).enumerate() {
        let name = inst.name().unwrap_or("");
        // what an SGPR write leaves there is no longer the descriptor
        if let Some(Operand::Scalar { code, dwords }) = sgpr_dst(f) {
            for s in code..code.saturating_add(dwords).min(128) {
                list_rsrc[s as usize] = false;
            }
        }
        if let Fields::Smem { data: Some(Operand::Scalar { code, .. }), offset, .. } = f {
            if name == "s_load_dwordx4" && *offset == LIST_DESCRIPTOR && (*code as usize) < 128 {
                list_rsrc[*code as usize] = true;
            }
            continue;
        }
        let Fields::Buffer { data: Some(Operand::Vector { reg, dwords }), rsrc: Operand::Scalar { code: rsrc, .. }, .. } =
            f
        else {
            continue;
        };
        if !list_rsrc.get(*rsrc as usize).copied().unwrap_or(false) {
            if ray_tiles() {
                match name {
                    "buffer_load_format_x" => out.extend(ray_reader(&insts, &fields, n, *reg)),
                    "buffer_store_format_xyzw" if *dwords == 4 => out.extend(ray_writer(&insts, &fields, n, *reg)),
                    _ => {}
                }
            }
            continue;
        }
        match name {
            "buffer_load_format_x" => out.extend(reader(&insts, &fields, n, *reg)),
            "buffer_store_format_xyzw" if *dwords == 4 => out.extend(writer(&insts, &fields, n, *reg)),
            _ => {}
        }
    }
    out.sort_by_key(|s| s.at);
    out.dedup();
    out
}

/// `code` with the sites changed when [`on`]: how many.
pub(crate) fn patch(code: &mut [u8], wave64: bool) -> usize {
    if !on() {
        return 0;
    }
    let sites = sites(code, wave64);
    let mut done = 0;
    for s in &sites {
        let Some(bytes) = code.get_mut(s.at..s.at + 4) else {
            continue;
        };
        if u32::from_le_bytes(bytes.try_into().expect("4 bytes")) == s.stock {
            bytes.copy_from_slice(&s.ours.to_le_bytes());
            done += 1;
        }
    }
    done
}

/// The scalar registers an instruction writes, if any (not its carry or lane-mask results).
fn sgpr_dst(f: &Fields) -> Option<Operand> {
    match f {
        Fields::Sop { dst, .. } => *dst,
        Fields::Valu(v) => v.dst,
        Fields::Smem { data, .. } => *data,
        _ => None,
    }
    .filter(|o| matches!(o, Operand::Scalar { .. }))
}

/// Whether the instruction writes SGPR `code`.
fn writes_sgpr(f: &Fields, code: u8) -> bool {
    matches!(sgpr_dst(f), Some(Operand::Scalar { code: c, dwords }) if c <= code && code < c.saturating_add(dwords))
}

/// Whether the instruction writes VGPR `reg`.
fn writes_vgpr(f: &Fields, reg: u8) -> bool {
    let dst = match f {
        Fields::Valu(v) => v.dst,
        Fields::Buffer { data, .. } => *data,
        Fields::Ds { dst, .. } => *dst,
        Fields::Flat { dst, .. } => *dst,
        _ => None,
    };
    matches!(dst, Some(Operand::Vector { reg: r, dwords }) if r <= reg && reg < r.saturating_add(dwords))
}

fn is_vgpr(o: &Operand, reg: u8) -> bool {
    matches!(o, Operand::Vector { reg: r, dwords: 1 } if *r == reg)
}

/// The field reads of the reader whose list word is loaded into `vw` at instruction `n`: in
/// the first lane's copy (`v_readfirstlane_b32 sR, vW`, then `s_bfe_u32` with the literal
/// fields), or per lane (`v_bfe_u32 _, vW, 0, 8` and `v_bfe_u32 _, vW, 8, 8`, VOP3 with
/// inline constants). Both of x and y, in one form, or nothing.
fn reader(insts: &[Instruction], fields: &[Fields], n: usize, vw: u8) -> Vec<Site> {
    let end = (n + 1 + READ_WINDOW).min(insts.len());
    let (mut vx, mut vy) = (None, None);
    let mut sr = None;
    for m in n + 1..end {
        let Fields::Valu(v) = &fields[m] else {
            if writes_vgpr(&fields[m], vw) {
                break;
            }
            continue;
        };
        let reads_vw = v.src.first().is_some_and(|o| is_vgpr(o, vw));
        match insts[m].name() {
            Some("v_readfirstlane_b32") if reads_vw && sr.is_none() => {
                if let Some(Operand::Scalar { code, dwords: 1 }) = v.dst {
                    sr = Some((m, code));
                }
            }
            Some("v_bfe_u32")
                if reads_vw
                    && insts[m].encoding == Encoding::Vop3
                    && insts[m].words.len() == 2
                    && v.neg == 0
                    && v.abs == 0 =>
            {
                let word = insts[m].words[1];
                let at = insts[m].offset + 4;
                // src1 bits 9-17, src2 bits 18-26
                let with = |src1: u8, src2: u8| (word & !(0x3ffff << 9)) | u32::from(src1) << 9 | u32::from(src2) << 18;
                match (v.src.get(1), v.src.get(2)) {
                    (Some(Operand::Const(CONST_0)), Some(Operand::Const(CONST_8))) => {
                        vx = Some(Site { at, stock: word, ours: with(CONST_0, CONST_9) })
                    }
                    (Some(Operand::Const(CONST_8)), Some(Operand::Const(CONST_8))) => {
                        vy = Some(Site { at, stock: word, ours: with(CONST_9, CONST_7) })
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        if writes_vgpr(&fields[m], vw) {
            break;
        }
    }
    if let (Some(x), Some(y)) = (vx, vy) {
        return vec![x, y];
    }
    let Some((m, sr)) = sr else {
        return Vec::new();
    };
    let (mut x, mut y) = (None, None);
    for k in m + 1..(m + 1 + READ_WINDOW).min(insts.len()) {
        if insts[k].name() == Some("s_bfe_u32")
            && insts[k].encoding == Encoding::Sop2
            && insts[k].words.len() == 2
            && let Fields::Sop { src, .. } = &fields[k]
            && matches!(src.first(), Some(Operand::Scalar { code, dwords: 1 }) if *code == sr)
        {
            let at = insts[k].offset + 4;
            match src.get(1) {
                Some(Operand::Literal(X_FIELD)) => x = Some(Site { at, stock: X_FIELD, ours: WIDE_X_FIELD }),
                Some(Operand::Literal(Y_FIELD)) => y = Some(Site { at, stock: Y_FIELD, ours: WIDE_Y_FIELD }),
                _ => {}
            }
        }
        if writes_sgpr(&fields[k], sr) {
            break;
        }
    }
    match (x, y) {
        (Some(x), Some(y)) => vec![x, y],
        _ => Vec::new(),
    }
}

/// The shift of the y of the word the writer at instruction `n` stores from `vd`.
fn writer(insts: &[Instruction], fields: &[Fields], n: usize, vd: u8) -> Vec<Site> {
    let start = n.saturating_sub(WRITE_WINDOW);
    // the v_or3_b32 that makes vd (the copies into vd+1..vd+3 are of it)
    let Some(or3) = (start..n).rev().find(|&m| writes_vgpr(&fields[m], vd)) else {
        return Vec::new();
    };
    if insts[or3].name() != Some("v_or3_b32") {
        return Vec::new();
    }
    let Fields::Valu(v) = &fields[or3] else {
        return Vec::new();
    };
    let srcs: Vec<u8> = v
        .src
        .iter()
        .filter_map(|o| match o {
            Operand::Vector { reg, dwords: 1 } => Some(*reg),
            _ => None,
        })
        .collect();
    if srcs.len() != 3 || v.neg != 0 || v.abs != 0 {
        return Vec::new();
    }
    // each source's last writer before the v_or3_b32, if a left shift by a constant
    let shift_of = |reg: u8| -> Option<(usize, u8)> {
        let m = (start..or3).rev().find(|&m| writes_vgpr(&fields[m], reg))?;
        if insts[m].name() != Some("v_lshlrev_b32") {
            return None;
        }
        let Fields::Valu(s) = &fields[m] else {
            return None;
        };
        match s.src.first() {
            Some(Operand::Const(c)) if s.sdwa.is_none() && s.dpp.is_none() => Some((m, *c)),
            _ => None,
        }
    };
    let shifts: Vec<Option<(usize, u8)>> = srcs.iter().map(|&r| shift_of(r)).collect();
    let by8: Vec<usize> = shifts.iter().flatten().filter(|s| s.1 == CONST_8).map(|s| s.0).collect();
    let by16 = shifts.iter().flatten().filter(|s| s.1 == CONST_16).count();
    let [m] = by8[..] else {
        return Vec::new();
    };
    if by16 != 1 {
        return Vec::new();
    }
    // src0 of v_lshlrev_b32: bits 0-8 of the first dword (VOP2) or of the second (VOP3)
    let inst = &insts[m];
    let (word, at) = match inst.encoding {
        Encoding::Vop2 if !inst.words.is_empty() => (0, inst.offset),
        Encoding::Vop3 if inst.words.len() >= 2 => (1, inst.offset + 4),
        _ => return Vec::new(),
    };
    let stock = inst.words[word];
    if stock & 0x1ff != u32::from(CONST_8) {
        return Vec::new();
    }
    vec![Site { at, stock, ours: (stock & !0x1ff) | u32::from(CONST_9) }]
}

/// The ray tiles' reader whose word is loaded into `vw` at instruction `n`: its x mask and y
/// field, both or nothing.
fn ray_reader(insts: &[Instruction], fields: &[Fields], n: usize, vw: u8) -> Vec<Site> {
    let end = (n + 1 + READ_WINDOW).min(insts.len());
    let Some((m, sr)) = (n + 1..end).find_map(|m| {
        let Fields::Valu(v) = &fields[m] else { return None };
        if insts[m].name() != Some("v_readfirstlane_b32") || !v.src.first().is_some_and(|o| is_vgpr(o, vw)) {
            return None;
        }
        match v.dst {
            Some(Operand::Scalar { code, dwords: 1 }) => Some((m, code)),
            _ => None,
        }
    }) else {
        return Vec::new();
    };
    if (n + 1..m).any(|k| writes_vgpr(&fields[k], vw)) {
        return Vec::new();
    }
    let scalar = |o: Option<&Operand>, r: u8| matches!(o, Some(Operand::Scalar { code, dwords: 1 }) if *code == r);
    let (mut sa, mut x, mut y) = (None, None, None);
    for k in m + 1..(m + 1 + READ_WINDOW).min(insts.len()) {
        let Fields::Sop { dst, src, .. } = &fields[k] else {
            if writes_sgpr(&fields[k], sr) || sa.is_some_and(|a| writes_sgpr(&fields[k], a)) {
                break;
            }
            continue;
        };
        let lit = insts[k].encoding == Encoding::Sop2 && insts[k].words.len() == 2;
        match insts[k].name() {
            Some("s_lshl_b32") if sa.is_none() && scalar(src.first(), sr) && src.get(1) == Some(&Operand::Const(CONST_3)) => {
                if let Some(Operand::Scalar { code, dwords: 1 }) = dst {
                    sa = Some(*code);
                    // (the and's source; read on below whatever it overwrites)
                    if *code == sr {
                        break;
                    }
                    continue;
                }
            }
            Some("s_bfe_u32") if lit && scalar(src.first(), sr) && src.get(1) == Some(&Operand::Literal(RAY_Y_FIELD)) => {
                y = Some(Site { at: insts[k].offset + 4, stock: RAY_Y_FIELD, ours: WIDE_RAY_Y_FIELD });
            }
            Some("s_and_b32")
                if lit
                    && sa.is_some_and(|a| scalar(src.first(), a))
                    && src.get(1) == Some(&Operand::Literal(RAY_X_MASK)) =>
            {
                x = Some(Site { at: insts[k].offset + 4, stock: RAY_X_MASK, ours: WIDE_RAY_X_MASK });
            }
            _ => {}
        }
        if x.is_some() && y.is_some() {
            break;
        }
        if writes_sgpr(&fields[k], sr) || sa.is_some_and(|a| writes_sgpr(&fields[k], a)) {
            break;
        }
    }
    match (x, y) {
        (Some(x), Some(y)) => vec![x, y],
        _ => Vec::new(),
    }
}

/// The ray tiles' writer that stores the word in `vd` at instruction `n`: the shift of its y
/// and the conversion of its max t, both or nothing.
fn ray_writer(insts: &[Instruction], fields: &[Fields], n: usize, vd: u8) -> Vec<Site> {
    let start = n.saturating_sub(WRITE_WINDOW);
    let last = |reg: u8, before: usize| (start..before).rev().find(|&m| writes_vgpr(&fields[m], reg));
    let Some(or) = last(vd, n) else {
        return Vec::new();
    };
    let Fields::Valu(v) = &fields[or] else {
        return Vec::new();
    };
    if insts[or].name() != Some("v_or_b32") || v.sdwa.is_some() || v.dpp.is_some() || v.neg != 0 || v.abs != 0 {
        return Vec::new();
    }
    let srcs: Vec<u8> = v
        .src
        .iter()
        .filter_map(|o| match o {
            Operand::Vector { reg, dwords: 1 } => Some(*reg),
            _ => None,
        })
        .collect();
    let [a, b] = srcs[..] else {
        return Vec::new();
    };
    let (mut shift, mut key) = (None, None);
    for reg in [a, b] {
        let Some(m) = last(reg, or) else {
            return Vec::new();
        };
        let inst = &insts[m];
        let Fields::Valu(w) = &fields[m] else {
            return Vec::new();
        };
        match inst.name() {
            Some("v_lshl_or_b32")
                if inst.encoding == Encoding::Vop3
                    && inst.words.len() == 2
                    && w.neg == 0
                    && w.abs == 0
                    && w.src.get(1) == Some(&Operand::Const(CONST_8)) =>
            {
                let word = inst.words[1];
                if (word >> 9) & 0x1ff != u32::from(CONST_8) {
                    return Vec::new();
                }
                shift = Some(Site { at: inst.offset + 4, stock: word, ours: (word & !(0x1ff << 9)) | u32::from(CONST_9) << 9 });
            }
            Some("v_cvt_f16_f32") if inst.words.len() == 2 => {
                let (Some(sdwa), Some(Operand::Vector { reg: dst, dwords: 1 }), Some(Operand::Vector { reg: src, dwords: 1 })) =
                    (w.sdwa, w.dst, w.src.first().copied())
                else {
                    return Vec::new();
                };
                // WORD_1, padded with zeros, the whole of the source, no modifiers
                if sdwa.dst_sel != 5 || sdwa.dst_unused != 0 || sdwa.src_sel[0] != 6 || sdwa.sext & 1 != 0 {
                    return Vec::new();
                }
                if w.neg != 0 || w.abs != 0 || w.clamp || w.omod != 0 {
                    return Vec::new();
                }
                let and = VOP2_AND_B32 << 25 | u32::from(dst) << 17 | u32::from(src) << 9 | LITERAL;
                key = Some([
                    Site { at: inst.offset, stock: inst.words[0], ours: and },
                    Site { at: inst.offset + 4, stock: inst.words[1], ours: RAY_KEY_MASK },
                ]);
            }
            _ => return Vec::new(),
        }
    }
    match (shift, key) {
        (Some(s), Some([k0, k1])) => vec![s, k0, k1],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(words: &[u32]) -> Vec<u8> {
        words.iter().chain(&[0xbf81_0000]).flat_map(|w| w.to_le_bytes()).collect()
    }

    /// The sites' instructions as they read after the patch, by offset.
    fn patched(code: &[u8], sites: &[Site]) -> Vec<(usize, String)> {
        let before = gfx10::decode(code).unwrap();
        let mut c = code.to_vec();
        for s in sites {
            assert_eq!(u32::from_le_bytes(c[s.at..s.at + 4].try_into().unwrap()), s.stock);
            c[s.at..s.at + 4].copy_from_slice(&s.ours.to_le_bytes());
        }
        let after = gfx10::decode(&c).unwrap();
        assert_eq!(before.len(), after.len());
        before
            .iter()
            .zip(&after)
            .filter(|(a, b)| {
                assert_eq!(a.offset, b.offset);
                a.text(false) != b.text(false)
            })
            .map(|(_, b)| (b.offset, b.text(false)))
            .collect()
    }

    /// CS_ClassifyRayTiles (690e2883f9dd25d8) from 0x740 to its end: both of its lists' words.
    #[test]
    fn ray_tile_writer() {
        let c = code(&[
            0xf4080024, 0xfa000100, 0xf4080124, 0xfa000120, 0x7e000281, 0x8f08850b, 0xd50f0001, 0x000018ff, 0x477fe000,
            0xd76f000b, 0x045d1104, 0x7e0c0280, 0x7e100300, 0x7e0a0280, 0x7e1214f9, 0x00060501, 0x7e0e0280, 0xbf06800d,
            0x3808130b, 0xbf8cc07f, 0xe0c84000, 0x08010800, 0x7e000000, 0xf4240218, 0xfa000970, 0xbf8cc07f, 0x93040b08,
            0x93040904, 0xbf8c3f70, 0x4a101004, 0xe01c2000, 0x80000408, 0xbf850019, 0xf4080124, 0xfa0000c0, 0x8f0b850e,
            0x7e000000, 0xf4080024, 0xfa0000e0, 0xd50f0004, 0x000014ff, 0x477fe000, 0x7e0c0280, 0x7e0a0280, 0x7e0e0280,
            0x7e0814f9, 0x00060504, 0x3808090b, 0xbf8cc07f, 0xe0c84000, 0x0b010000, 0x7e000000, 0x93040e08, 0x93040904,
            0xbf8c3f70, 0x4a000004, 0xe01c2000, 0x80000400,
        ]);
        let sites = sites(&c, false);
        assert_eq!(sites.iter().map(|s| s.at).collect::<Vec<_>>(), [0x28, 0x38, 0x3c, 0xb4, 0xb8]);
        assert_eq!(
            patched(&c, &sites),
            [
                (0x24, "v_lshl_or_b32 v11, v4, 9, v23".to_owned()),
                (0x38, "v_and_b32 v9, lit(0xfffe0000), v1".to_owned()),
                (0xb4, "v_and_b32 v4, lit(0xfffe0000), v4".to_owned()),
            ]
        );
    }

    /// CS_GatherRaymarchedLocalLightsClassified1 (dafaedf3b3cf3c09) from 0x88: its tile's x and y.
    #[test]
    fn ray_tile_reader() {
        let c = code(&[
            0xf4240008, 0xfa000970, 0xf4080220, 0xfa000000, 0xf4241088, 0xfa0001d0, 0xbf8cc07f, 0x7e1c1044, 0x93000001,
            0x81000200, 0x7e080200, 0xe0002000, 0x80020404, 0x7e000000, 0xf40c0220, 0xfa000080, 0xbf8c3f70, 0x7e000504,
            0x8f018300, 0x9382ff00, 0x00080008, 0x8700ff01, 0x000007f8, 0xd7460001, 0x04050402, 0x4a000000,
        ]);
        let sites = sites(&c, false);
        assert_eq!(
            patched(&c, &sites),
            [
                (0x4c, "s_bfe_u32 s2, s0, lit(0x00080009)".to_owned()),
                (0x54, "s_and_b32 s0, s1, lit(0x00000ff8)".to_owned()),
            ]
        );
    }
}
