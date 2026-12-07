//! Scans every program of a `created-shaders.bin` for bit fields that hold a screen x
//! (tile or pixel) and are just wide enough for the console's 3840 pixels: a register
//! read as a pair of fields `(0, N)` and `(N, K)` (bfe, or and+shift), N 6..=13, from the
//! same value before it is written again. Prints per hit the program hash, stage, the
//! fields, whether `wide_tiles::sites` covers the program, and the table offset of the
//! descriptor the value was loaded through (when it was a buffer load).
//!
//! `widescan FILE [--dis HASH]` (`--dis`: print the program's code).

use larp_shader::gfx10::{self, Fields, Operand};
use larp_shader::{Container, FourCC};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
enum Reg {
    S(u8),
    V(u8),
}

fn reg_of(o: &Operand) -> Option<Reg> {
    match o {
        Operand::Scalar { code, dwords: 1 } => Some(Reg::S(*code)),
        Operand::Vector { reg, dwords: 1 } => Some(Reg::V(*reg)),
        _ => None,
    }
}

fn konst(o: &Operand) -> Option<u32> {
    match o {
        Operand::Const(c) if (128..=192).contains(c) => Some(u32::from(*c) - 128),
        Operand::Literal(l) => Some(*l),
        _ => None,
    }
}

fn dst_regs(f: &Fields) -> Vec<Reg> {
    let d = match f {
        Fields::Sop { dst, .. } => *dst,
        Fields::Valu(v) => v.dst,
        Fields::Smem { data, .. } => *data,
        Fields::Buffer { data, .. } => *data,
        Fields::Ds { dst, .. } => *dst,
        Fields::Flat { dst, .. } => *dst,
        Fields::Image { data, .. } => Some(*data),
        _ => None,
    };
    match d {
        Some(Operand::Scalar { code, dwords }) => (code..code.saturating_add(dwords)).map(Reg::S).collect(),
        Some(Operand::Vector { reg, dwords }) => (reg..reg.saturating_add(dwords)).map(Reg::V).collect(),
        _ => Vec::new(),
    }
}

/// How the field read at `n` is scaled next: the shift (or log2 of the multiplier) of the
/// first instruction in the next few that shifts or multiplies its result by a constant.
fn scale(insts: &[gfx10::Instruction], fields: &[Fields], n: usize) -> String {
    let Some(d) = dst_regs(&fields[n]).first().copied() else { return "-".into() };
    for m in n + 1..(n + 20).min(insts.len()) {
        let name = insts[m].name().unwrap_or("");
        let src: Vec<Operand> = match &fields[m] {
            Fields::Valu(v) => v.src.clone(),
            Fields::Sop { src, .. } => src.clone(),
            _ => Vec::new(),
        };
        let reads = |i: usize| src.get(i).and_then(reg_of) == Some(d);
        let k = |i: usize| src.get(i).and_then(konst);
        let r = match name {
            "s_lshl_b32" if reads(0) => k(1).map(|s| format!("shl{s}")),
            "v_lshlrev_b32" if reads(1) => k(0).map(|s| format!("shl{s}")),
            "v_lshl_add_u32" | "v_lshl_or_b32" if reads(0) => k(1).map(|s| format!("shl{s}")),
            "s_lshl1_add_u32" if reads(0) => Some("shl1".into()),
            "s_lshl2_add_u32" if reads(0) => Some("shl2".into()),
            "s_lshl3_add_u32" if reads(0) => Some("shl3".into()),
            "s_lshl4_add_u32" if reads(0) => Some("shl4".into()),
            "s_mul_i32" | "v_mul_u32_u24" | "v_mul_lo_u32" | "v_mad_u32_u24" if reads(0) || reads(1) => {
                (if reads(0) { k(1) } else { k(0) }).map(|c| format!("mul{c}"))
            }
            "v_cvt_f32_u32" | "v_cvt_f32_i32" if reads(0) => {
                // the float's next use with a constant
                let c = dst_regs(&fields[m]).first().copied();
                let mut what = "cvt".to_string();
                for q in m + 1..(m + 12).min(insts.len()) {
                    if let Fields::Valu(v) = &fields[q]
                        && v.src.iter().any(|o| reg_of(o) == c && c.is_some())
                    {
                        if let Some(l) = v.src.iter().find_map(|o| match o {
                            Operand::Literal(l) => Some(*l),
                            _ => None,
                        }) {
                            what = format!("cvt*{}{:e}", insts[q].name().unwrap_or("?"), f32::from_bits(l));
                        }
                        break;
                    }
                }
                Some(what)
            }
            _ => None,
        };
        if let Some(r) = r {
            return r;
        }
        if dst_regs(&fields[m]).contains(&d) {
            break;
        }
    }
    "-".into()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap();
    let mut dis: Vec<String> = Vec::new();
    while let Some(a) = args.next() {
        if a == "--dis" {
            dis.push(args.next().unwrap());
        }
    }
    let bytes = std::fs::read(&path).unwrap();
    let mut at = 8;
    let (mut containers, mut programs) = (0, 0);
    while at + 4 <= bytes.len() {
        let len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        if at + 4 + len > bytes.len() {
            break;
        }
        let c = &bytes[at + 4..at + 4 + len];
        at += 4 + len;
        containers += 1;
        let id = blake3::hash(c).to_hex()[..16].to_owned();
        // `XLATE=1`: translate the `--dis` containers (wide tiles on with `WIDE=1`).
        if std::env::var("XLATE").is_ok() {
            if dis.contains(&id) {
                larp_shader::wide_tiles::set(std::env::var("WIDE").is_ok());
                let r = larp_shader::emit::translate(c);
                match r {
                    Ok(sh) => println!("XLATE {id} ok {} bytes {}", sh.dxil.len(), &blake3::hash(&sh.dxil).to_hex()[..16]),
                    Err(e) => println!("XLATE {id} err {e:?}"),
                }
            }
            continue;
        }
        let Ok(k) = Container::parse(c) else { continue };
        if dis.contains(&id) {
            for part in &k.parts {
                let txt: String = part.data.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '\n' }).collect();
                let strs: Vec<&str> = txt.split('\n').filter(|w| w.len() >= 6).take(12).collect();
                println!("=== part {} {} bytes {:?}", String::from_utf8_lossy(&part.fourcc.0), part.data.len(), strs);
            }
        }
        let pname: String = k
            .parts
            .iter()
            .find(|p| &p.fourcc.0 == b"PSV0")
            .map(|p| {
                let txt: String = p.data.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '\n' }).collect();
                txt.split('\n').filter(|w| w.len() >= 6).max_by_key(|w| w.len()).unwrap_or("").to_owned()
            })
            .unwrap_or_default();
        if std::env::var("NAMES").is_ok() {
            println!("NAME {id} {pname}");
        }
        let Some(d) = k.part(FourCC::DXIL) else { continue };
        let Ok(progs) = larp_shader::native_programs(d.data) else { continue };
        for p in progs {
            programs += 1;
            let Ok(insts) = gfx10::decode(&p.code) else { continue };
            let fields: Vec<Fields> = insts.iter().map(|i| i.fields(p.wave64)).collect();
            // `HEX=id:from:to`: the program's code dwords in [from, to) (hex byte offsets).
            if let Ok(h) = std::env::var("HEX") {
                let v: Vec<&str> = h.split(':').collect();
                if v[0] == id {
                    let (a, b) = (usize::from_str_radix(v[1], 16).unwrap(), usize::from_str_radix(v[2], 16).unwrap());
                    let words: Vec<String> = p.code[a..b].chunks(4).map(|c| format!("0x{:08x}", u32::from_le_bytes(c.try_into().unwrap()))).collect();
                    println!("HEX {}", words.join(", "));
                }
            }
            // `SITES=1`: each compute program's wide sites (`wide_tiles::sites`), with the
            // instructions they change before and after.
            if std::env::var("SITES").is_ok() && matches!(p.stage, larp_shader::HwStage::Cs) {
                let sites = larp_shader::wide_tiles::sites(&p.code, p.wave64);
                if !sites.is_empty() {
                    let mut code = p.code.clone();
                    for s in &sites {
                        assert_eq!(u32::from_le_bytes(code[s.at..s.at + 4].try_into().unwrap()), s.stock);
                        code[s.at..s.at + 4].copy_from_slice(&s.ours.to_le_bytes());
                    }
                    let after = gfx10::decode(&code).expect("patched code decodes");
                    assert_eq!(after.len(), insts.len(), "{id}: instruction count");
                    println!("SITES {id} {} {pname}", sites.len());
                    for (a, b) in insts.iter().zip(&after) {
                        assert_eq!(a.offset, b.offset);
                        let (ta, tb) = (a.text(p.wave64), b.text(p.wave64));
                        if ta != tb {
                            println!("  {:6x}: {ta}\n       -> {tb}", a.offset);
                        }
                    }
                }
            }
            // `DUMP=DIR`: every compute program's code into DIR/<id>.s (first line: name).
            if let Ok(dir) = std::env::var("DUMP") {
                if matches!(p.stage, larp_shader::HwStage::Cs) {
                    use std::fmt::Write as _;
                    let mut out = format!("=== {id} {pname} wave64={}\n", p.wave64);
                    for i in &insts {
                        let _ = writeln!(out, "{:6x}: {}", i.offset, i.text(p.wave64));
                    }
                    std::fs::write(format!("{dir}/{id}.s"), out).unwrap();
                }
            }
            if dis.contains(&id) {
                println!("=== {id} {:?} wave64={}", p.stage, p.wave64);
                for i in &insts {
                    println!("{:6x}: {}", i.offset, i.text(p.wave64));
                }
            }
            // per register: the descriptor table offset it was loaded through, and the
            // fields read from it since its last write
            let mut origin: HashMap<Reg, String> = HashMap::new();
            let mut rsrc_off: HashMap<u8, i32> = HashMap::new();
            let mut read: HashMap<Reg, Vec<(u32, u32, usize)>> = HashMap::new();
            let mut hits: Vec<String> = Vec::new();
            let flush = |r: Reg, read: &mut HashMap<Reg, Vec<(u32, u32, usize)>>, origin: &HashMap<Reg, String>, hits: &mut Vec<String>| {
                if let Some(fs) = read.remove(&r) {
                    for &(o0, w0, at0) in &fs {
                        if o0 != 0 || !(6..=13).contains(&w0) {
                            continue;
                        }
                        for &(o1, w1, _) in &fs {
                            if o1 == w0 && w1 > 0 {
                                hits.push(format!(
                                    "{:?}@{:x} x=(0,{w0}) y=({o1},{w1}) xscale={} all={} from {}",
                                    r,
                                    insts[at0].offset,
                                    scale(&insts, &fields, at0),
                                    {
                                        let mut v: Vec<(u32, u32)> = fs.iter().map(|f| (f.0, f.1)).collect();
                                        v.sort();
                                        v.dedup();
                                        v.iter().map(|(o, w)| format!("{o}:{w}")).collect::<Vec<_>>().join(",")
                                    },
                                    origin.get(&r).cloned().unwrap_or_else(|| "?".into())
                                ));
                            }
                        }
                    }
                }
            };
            for (idx, (inst, f)) in insts.iter().zip(&fields).enumerate() {
                let name = inst.name().unwrap_or("");
                // field reads
                let mut field: Option<(Reg, u32, u32)> = None;
                match (name, f) {
                    ("s_bfe_u32", Fields::Sop { src, .. }) => {
                        if let (Some(r), Some(l)) = (src.first().and_then(reg_of), src.get(1).and_then(konst)) {
                            field = Some((r, l & 0x1f, (l >> 16) & 0x7f));
                        }
                    }
                    ("v_bfe_u32", Fields::Valu(v)) => {
                        if let (Some(r), Some(o), Some(w)) =
                            (v.src.first().and_then(reg_of), v.src.get(1).and_then(konst), v.src.get(2).and_then(konst))
                        {
                            field = Some((r, o, w));
                        }
                    }
                    ("v_and_b32" | "s_and_b32", _) => {
                        let src = match f {
                            Fields::Valu(v) => v.src.clone(),
                            Fields::Sop { src, .. } => src.clone(),
                            _ => Vec::new(),
                        };
                        for (a, b) in [(0, 1), (1, 0)] {
                            if let (Some(m), Some(r)) = (src.get(a).and_then(konst), src.get(b).and_then(reg_of))
                                && m != 0
                                && (m + 1).is_power_of_two()
                            {
                                field = Some((r, 0, m.count_ones()));
                            }
                        }
                    }
                    (n @ ("v_cvt_f32_ubyte0" | "v_cvt_f32_ubyte1" | "v_cvt_f32_ubyte2" | "v_cvt_f32_ubyte3"), Fields::Valu(v)) => {
                        if let Some(r) = v.src.first().and_then(reg_of) {
                            let k = u32::from(n.as_bytes()[n.len() - 1] - b'0');
                            field = Some((r, 8 * k, 8));
                        }
                    }
                    ("v_lshrrev_b32", Fields::Valu(v)) => {
                        if let (Some(s), Some(r)) = (v.src.first().and_then(konst), v.src.get(1).and_then(reg_of)) {
                            field = Some((r, s, 32 - s.min(32)));
                        }
                    }
                    ("s_lshr_b32", Fields::Sop { src, .. }) => {
                        if let (Some(r), Some(s)) = (src.first().and_then(reg_of), src.get(1).and_then(konst)) {
                            field = Some((r, s, 32 - s.min(32)));
                        }
                    }
                    _ => {}
                }
                if let Some((r, o, w)) = field {
                    read.entry(r).or_default().push((o, w, idx));
                }
                // readfirstlane carries the origin
                if name == "v_readfirstlane_b32"
                    && let Fields::Valu(v) = f
                    && let (Some(d), Some(s)) = (v.dst.as_ref().and_then(reg_of), v.src.first().and_then(reg_of))
                {
                    let o = origin.get(&s).cloned();
                    flush(d, &mut read, &origin, &mut hits);
                    match o {
                        Some(o) => origin.insert(d, o),
                        None => origin.remove(&d),
                    };
                    continue;
                }
                for r in dst_regs(f) {
                    flush(r, &mut read, &origin, &mut hits);
                    origin.remove(&r);
                }
                if let Fields::Smem { data: Some(Operand::Scalar { code, .. }), offset, .. } = f {
                    if name.starts_with("s_load_dwordx4") || name.starts_with("s_load_dwordx8") {
                        rsrc_off.insert(*code, *offset);
                    } else if name.starts_with("s_buffer_load") || name.starts_with("s_load_dword") {
                        if let Some(Operand::Scalar { code, dwords }) = match f {
                            Fields::Smem { data, .. } => data,
                            _ => &None,
                        } {
                            for s in *code..code.saturating_add(*dwords) {
                                origin.insert(Reg::S(s), format!("{name}+{offset:#x}"));
                            }
                        }
                    }
                }
                if let Fields::Buffer { data: Some(Operand::Vector { reg, dwords }), rsrc: Operand::Scalar { code, .. }, .. } = f
                    && name.contains("load")
                {
                    let off = rsrc_off.get(code).map_or("?".into(), |o| format!("{o:#x}"));
                    for v in *reg..reg.saturating_add(*dwords) {
                        origin.insert(Reg::V(v), format!("{name} rsrc@{off}"));
                    }
                }
                if let Fields::Ds { dst: Some(Operand::Vector { reg, dwords }), .. } = f {
                    for v in *reg..reg.saturating_add(*dwords) {
                        origin.insert(Reg::V(v), format!("{name}"));
                    }
                }
            }
            // writers: a v_or3_b32 / v_lshl_or_b32 / s_or_b32 whose sources include a value
            // shifted left by 8 and one shifted by 16 (x | y << 8 | c << 16), and stores through
            // a descriptor loaded from 0x780
            {
                let mut shl: HashMap<Reg, u32> = HashMap::new();
                let mut rs780: HashMap<u8, bool> = HashMap::new();
                for (inst, f) in insts.iter().zip(&fields) {
                    let name = inst.name().unwrap_or("");
                    let src: Vec<Operand> = match f {
                        Fields::Valu(v) => v.src.clone(),
                        Fields::Sop { src, .. } => src.clone(),
                        _ => Vec::new(),
                    };
                    let mut new_shl = None;
                    match name {
                        "v_lshlrev_b32" => new_shl = src.first().and_then(konst),
                        "s_lshl_b32" => new_shl = src.get(1).and_then(konst),
                        "v_or3_b32" | "v_lshl_or_b32" | "s_or_b32" | "v_or_b32" => {
                            let mut sh: Vec<u32> = src.iter().filter_map(|o| reg_of(o).and_then(|r| shl.get(&r).copied())).collect();
                            if name == "v_lshl_or_b32" {
                                if let Some(k) = src.get(1).and_then(konst) {
                                    sh.push(k);
                                }
                            }
                            sh.sort();
                            if sh.contains(&8) && (sh.contains(&16) || name != "v_or3_b32") && !sh.iter().any(|&k| k != 8 && k != 16) {
                                hits.push(format!("WRITER {name}@{:x} shifts={sh:?}", inst.offset));
                            }
                        }
                        _ => {}
                    }
                    for r in dst_regs(f) {
                        shl.remove(&r);
                        if let Reg::S(c) = r { rs780.remove(&c); }
                    }
                    if let (Some(k), Some(d)) = (new_shl, dst_regs(f).first()) {
                        shl.insert(*d, k);
                    }
                    if let Fields::Smem { data: Some(Operand::Scalar { code, .. }), offset, .. } = f
                        && name == "s_load_dwordx4" && *offset == 0x780 {
                        rs780.insert(*code, true);
                    }
                    if let Fields::Buffer { rsrc: Operand::Scalar { code, .. }, .. } = f
                        && name.contains("store") && rs780.contains_key(code) {
                        hits.push(format!("STORE780 {name}@{:x}", inst.offset));
                    }
                }
            }
            // resolution literals: integer or float 3840/2160 and their tile counts, reciprocals
            {
                let ints: &[u32] = &[3840, 2160, 3839, 2159, 240, 135, 136, 480, 270, 120, 68];
                let floats: &[f32] = &[3840.0, 2160.0, 1.0 / 3840.0, 1.0 / 2160.0, 240.0, 135.0, 1.0 / 240.0, 1.0 / 135.0, 0.5 / 3840.0, 0.5 / 2160.0];
                for (inst, f) in insts.iter().zip(&fields) {
                    let name = inst.name().unwrap_or("");
                    let src: Vec<Operand> = match f {
                        Fields::Valu(v) => v.src.clone(),
                        Fields::Sop { src, .. } => src.clone(),
                        _ => Vec::new(),
                    };
                    for o in &src {
                        if let Operand::Literal(l) = o {
                            let fl = f32::from_bits(*l);
                            let is_f = floats.iter().any(|x| (fl - x).abs() <= x.abs() * 1e-6);
                            let is_i = ints.contains(l) && (name.contains("mul") || name.contains("mad") || name.contains("cmp") || name.contains("min") || name.contains("max"));
                            if is_f || is_i {
                                hits.push(format!("LITERAL {name}@{:x} {l:#x} ({}{})", inst.offset, l, if is_f { format!(" f={fl}") } else { String::new() }));
                            }
                        }
                    }
                }
            }
            // image writes whose x address is a value shifted right (a downsampled screen grid)
            for (n, (inst, f)) in insts.iter().zip(&fields).enumerate() {
                let name = inst.name().unwrap_or("");
                if !(name.starts_with("image_store") || name.starts_with("image_atomic")) {
                    continue;
                }
                let Fields::Image { addr, .. } = f else { continue };
                let Some(Operand::Vector { reg, .. }) = addr.first() else { continue };
                let x = Reg::V(*reg);
                if let Some(m) = (n.saturating_sub(200)..n).rev().find(|&m| dst_regs(&fields[m]).contains(&x)) {
                    let wn = insts[m].name().unwrap_or("");
                    let src: Vec<Operand> = match &fields[m] { Fields::Valu(v) => v.src.clone(), _ => Vec::new() };
                    let how = match wn {
                        "v_lshrrev_b32" => src.first().and_then(konst).map(|k| format!("shr{k}")),
                        "v_bfe_u32" => src.get(1).and_then(konst).map(|k| format!("bfe{k}")),
                        "v_cvt_u32_f32" | "v_cvt_i32_f32" => Some("cvt".into()),
                        _ => None,
                    };
                    if let Some(h) = how {
                        hits.push(format!("IMGWRITE {name}@{:x} x<-{wn}@{:x} {h}", inst.offset, insts[m].offset));
                    }
                }
            }
            // every typed load through a 0x780 descriptor: the fields read from it (or its
            // first-lane copy) in the next 40 instructions
            {
                let mut rs780: HashMap<u8, bool> = HashMap::new();
                let wide = if p.stage == larp_shader::HwStage::Cs { larp_shader::wide_tiles::sites(&p.code, p.wave64) } else { Vec::new() };
                for (n, (inst, f)) in insts.iter().zip(&fields).enumerate() {
                    let name = inst.name().unwrap_or("");
                    if let Fields::Smem { data: Some(Operand::Scalar { code, .. }), offset, .. } = f {
                        if name == "s_load_dwordx4" && *offset == 0x780 { rs780.insert(*code, true); } else { for c in *code..code.saturating_add(4) { rs780.remove(&c); } }
                    }
                    let Fields::Buffer { data: Some(Operand::Vector { reg, dwords: 1 }), rsrc: Operand::Scalar { code, .. }, .. } = f else { continue };
                    if !name.starts_with("buffer_load") || !rs780.contains_key(code) { continue; }
                    let mut regs = vec![Reg::V(*reg)];
                    let mut got: Vec<String> = Vec::new();
                    for m in n + 1..(n + 40).min(insts.len()) {
                        let nm = insts[m].name().unwrap_or("");
                        let src: Vec<Operand> = match &fields[m] { Fields::Valu(v) => v.src.clone(), Fields::Sop { src, .. } => src.clone(), _ => Vec::new() };
                        let reads = src.iter().any(|o| reg_of(o).is_some_and(|r| regs.contains(&r)));
                        if reads {
                            if nm == "v_readfirstlane_b32" { regs.extend(dst_regs(&fields[m])); }
                            let ks: Vec<String> = src.iter().filter_map(konst).map(|k| format!("{k:#x}")).collect();
                            got.push(format!("{nm}({})", ks.join(",")));
                        }
                        for d in dst_regs(&fields[m]) { if !(nm == "v_readfirstlane_b32" && reads) { regs.retain(|r| *r != d); } }
                        if regs.is_empty() { break; }
                    }
                    let covered = wide.iter().any(|w| w.at > inst.offset && w.at < inst.offset + 200);
                    hits.push(format!("LOAD780 {name}@{:x} covered={covered} uses={}", inst.offset, got.join(" ")));
                }
            }
            let rs: Vec<Reg> = read.keys().copied().collect();
            for r in rs {
                flush(r, &mut read, &origin, &mut hits);
            }
            if !hits.is_empty() {
                hits.sort();
                hits.dedup();
                let covered = if p.stage == larp_shader::HwStage::Cs {
                    larp_shader::wide_tiles::sites(&p.code, p.wave64).len()
                } else {
                    0
                };
                for h in &hits {
                    println!("{id} {:?} w64={} wide_sites={covered} {h} name={pname}", p.stage, p.wave64);
                }
            }
        }
    }
    eprintln!("{containers} containers, {programs} programs");
}
