//! DLSS 5 neural rendering (NGX's feature 18, `nvngx_dlssnr.dll`) on DLSS's
//! upscaled picture: the settings' `dlss5` switch and its options (the F10
//! menu's Upscaling tab, "DLSS 5"), all taken at once. Off by default.
//!
//! LOCAL TEST BUILDS ONLY. NVIDIA has published no SDK for this feature; the
//! parameter names here are the ones the runtime itself names (its strings:
//! `DLSSNR.Color`, `DLSSNR.Intensity`, ...). The runtime is not part of this
//! program and is not shipped with it: NGX loads it from the DLSS model folder
//! (`bin\dlss`, beside `nvngx_dlssd.dll`) if the person puts one there. A
//! runtime that is not NVIDIA's signed release is at the person's own risk.
//!
//! # Where it runs
//!
//! Right after a successful DLSS (SR or Ray Reconstruction) evaluation, on the
//! title's list where the upscale stands, before the sharpening pass
//! (`crate::sharpen`): the upscaled output is copied into a texture of ours,
//! which is the feature's colour, and the feature writes back into the output.
//! Depth and motion vectors are the title's, at the render size (their subrects
//! say so). The quality option is the runtime's `DLSSNR.ScalingRatio`: the part
//! of the output size its network works at (max 1, balanced 0.69, performance
//! the render size's part), as RenoDX's Crimson Desert add-on names its modes.
//!
//! Every failure is said once in the log and the picture stays as DLSS made it.
//! Three failed evaluations in a row, or a refused feature, give it up until
//! the switch is turned off and on again.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::barriers::{ACCESS_COPY_DEST, ACCESS_COPY_SOURCE, LAYOUT_COMMON, LAYOUT_UNORDERED_ACCESS};
use crate::dlss::{Map, Params, succeeded};
use crate::host::HostList;

/// NGX's feature number for DLSS neural rendering (the loader's table entry 18).
pub const NGX_FEATURE_NEURAL_RENDERING: i32 = 18;

/// The options, by their index in [`VALUES`] (`larp_game::settings::Dlss5`).
pub const ENABLED: u8 = 0;
pub const QUALITY: u8 = 1;
pub const INTENSITY: u8 = 2;
pub const STYLE: u8 = 3;
pub const LOCAL_STRUCTURE: u8 = 4;
pub const LOCAL_TONE: u8 = 5;
pub const SKIN_STRUCTURE: u8 = 6;
pub const AUTO_MASK: u8 = 7;
pub const PRESET: u8 = 8;
const KNOBS: usize = 9;

/// The quality option's value for "performance": the render size's part.
pub const QUALITY_RENDER: f64 = 0.0;

/// What each option is set to, an `f64`'s bits; NaN is "default": the
/// runtime's own value (nothing is passed), or for the switch, off.
static VALUES: [AtomicU64; KNOBS] = [const { AtomicU64::new(NAN) }; KNOBS];
const NAN: u64 = 0x7FF8_0000_0000_0000;

fn value(knob: u8) -> Option<f64> {
    let v = f64::from_bits(VALUES[usize::from(knob)].load(Relaxed));
    (!v.is_nan()).then_some(v)
}

/// The settings' value of one option (`None`: its default), from the next
/// upscale on. Turning the switch on again tries anew after a give-up.
pub fn ask(knob: u8, value_now: Option<f64>) {
    if usize::from(knob) >= KNOBS {
        return;
    }
    let was = asked();
    VALUES[usize::from(knob)].store(value_now.filter(|v| v.is_finite()).map_or(NAN, f64::to_bits), Relaxed);
    let now = asked();
    if was != now {
        tracing::info!(on = now, "DLSS 5: switched by the settings");
        if now {
            *GIVEN_UP.lock().unwrap_or_else(|e| e.into_inner()) = None;
            FAILS.store(0, Relaxed);
            *REFUSED.lock().unwrap_or_else(|e| e.into_inner()) = None;
            RESTART.store(true, Relaxed);
        } else {
            // Its feature (card memory) goes; lists that evaluated it hold their share.
            drop(FEATURE.lock().unwrap_or_else(|e| e.into_inner()).take());
        }
    } else if matches!(knob, QUALITY | PRESET) {
        // Creation-time values: the feature is made again at the next upscale.
        drop(FEATURE.lock().unwrap_or_else(|e| e.into_inner()).take());
        *REFUSED.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Whether the settings ask for DLSS 5.
pub fn asked() -> bool {
    value(ENABLED).is_some_and(|v| v >= 0.5)
}

/// What NGX said of the feature at DLSS's start (`crate::dlss::prepare`).
static CAPS: Mutex<Option<String>> = Mutex::new(None);
static AVAILABLE: AtomicBool = AtomicBool::new(false);

/// NGX's capability answers for feature 18, and whether a runtime is in the
/// model folder: said in the log, kept for the menu.
pub(crate) fn note_caps(available: Option<i32>, init_result: Option<i32>, needs_driver: Option<i32>, dll: Option<bool>) {
    AVAILABLE.store(available == Some(1), Relaxed);
    let line = format!(
        "DLSSNR.Available {available:?}, FeatureInitResult {}, NeedsUpdatedDriver {needs_driver:?}, nvngx_dlssnr.dll in the model folder: {}",
        init_result_text(init_result),
        match dll {
            Some(true) => "yes",
            Some(false) => "no",
            None => "no model folder",
        }
    );
    tracing::info!("DLSS 5 (neural rendering): {line}");
    *CAPS.lock().unwrap_or_else(|e| e.into_inner()) = Some(line);
}

/// Why it was given up (until the switch is turned on again).
static GIVEN_UP: Mutex<Option<String>> = Mutex::new(None);
static FAILS: AtomicU32 = AtomicU32::new(0);
const FAILURES: u32 = 3;
/// The next evaluation resets the feature's history (just switched on).
static RESTART: AtomicBool = AtomicBool::new(false);
/// Since the start: evaluations that worked and that failed.
static EVALUATED: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicU64 = AtomicU64::new(0);

fn give_up(why: String) {
    tracing::warn!("DLSS 5: {why}; the picture stays as DLSS makes it (turn DLSS 5 off and on in F10 to try again)");
    *GIVEN_UP.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
    drop(FEATURE.lock().unwrap_or_else(|e| e.into_inner()).take());
}

/// How DLSS 5 stands, for the menu.
pub fn status() -> String {
    if !asked() {
        return "off".to_owned();
    }
    if let Some(why) = GIVEN_UP.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return format!("given up: {why}");
    }
    if crate::dlss::ngx().is_none() {
        return "waiting for DLSS (only with DLSS as the upscaler)".to_owned();
    }
    let (ok, failed) = (EVALUATED.load(Relaxed), FAILED.load(Relaxed));
    let caps = CAPS.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    if ok > 0 {
        format!("on: {ok} frames ({failed} failed)")
    } else {
        format!("on, no frame yet ({caps})")
    }
}

/// A feature 18 and its parameter map, released with the last share.
struct Feature {
    handle: usize,
    params: usize,
    output: [u32; 2],
    /// The scaling ratio and preset it was made with (`f32` bits, preset or `u32::MAX`).
    made_with: (u32, u32),
}

// SAFETY: a handle and a map of the core's, used under its lock.
unsafe impl Send for Feature {}
// SAFETY: as above.
unsafe impl Sync for Feature {}

impl Drop for Feature {
    fn drop(&mut self) {
        let Some(ngx) = crate::dlss::ngx() else { return };
        let _held = crate::dlss::lock();
        // SAFETY: a handle and a map from the core, used by nothing still to
        // run (every list that evaluated it held a share).
        unsafe {
            let result = (ngx.release)(self.handle as *mut c_void);
            if !succeeded(result) {
                tracing::warn!(result = %result_text(result), "DLSS 5: the feature could not be released");
            }
            (ngx.destroy)(self.params as *mut Params);
        }
    }
}

static FEATURE: Mutex<Option<Arc<Feature>>> = Mutex::new(None);
/// What the last refused feature was made for: not tried again while asked the same.
static REFUSED: Mutex<Option<([u32; 2], (u32, u32))>> = Mutex::new(None);

/// Our copy of the upscaled output: the feature's colour.
static COPY: Mutex<Option<ID3D12Resource>> = Mutex::new(None);

/// The scaling ratio the quality option asks for at this render and output size.
fn scaling_ratio(render: [u32; 2], output: [u32; 2]) -> f32 {
    match value(QUALITY) {
        Some(v) if v > QUALITY_RENDER => v.clamp(0.25, 1.0) as f32,
        Some(_) => (render[0] as f32 / output[0].max(1) as f32).clamp(0.25, 1.0),
        // The default: max, as RenoDX's add-on defaults to.
        None => 1.0,
    }
}

fn made_with(render: [u32; 2], output: [u32; 2]) -> (u32, u32) {
    (scaling_ratio(render, output).to_bits(), value(PRESET).map_or(u32::MAX, |p| p as u32))
}

fn make(ngx: &crate::dlss::Ngx, list: *mut c_void, render: [u32; 2], output: [u32; 2]) -> Option<Feature> {
    let mut params = std::ptr::null_mut();
    // SAFETY: the export; it writes the map's pointer.
    let result = unsafe { (ngx.allocate)(&mut params) };
    if !succeeded(result) || params.is_null() {
        give_up(format!("no parameter map ({})", result_text(result)));
        return None;
    }
    let map = Map { params, layout: ngx.layout };
    let with = made_with(render, output);
    map.set_u32(c"CreationNodeMask", 1);
    map.set_u32(c"VisibilityNodeMask", 1);
    map.set_u32(c"Width", output[0]);
    map.set_u32(c"Height", output[1]);
    map.set_u32(c"OutWidth", output[0]);
    map.set_u32(c"OutHeight", output[1]);
    map.set_u32(c"DLSSNR.Width", output[0]);
    map.set_u32(c"DLSSNR.Height", output[1]);
    map.set_f32(c"DLSSNR.ScalingRatio", f32::from_bits(with.0));
    // The runtime computes its scaling ratio from this when asked (its own error text names it).
    map.set_i32(c"PerfQualityValue", crate::dlss::perf_quality(f32::from_bits(with.0)));
    map.set_i32(c"FreeMemOnReleaseFeature", 1);
    if with.1 != u32::MAX {
        map.set_u32(c"DLSSNR.Hint.Render.Preset", with.1);
    }
    let mut handle = std::ptr::null_mut();
    // SAFETY: an open host list, a map of the core's and its out pointer.
    let result = unsafe { (ngx.create)(list, NGX_FEATURE_NEURAL_RENDERING, params, &mut handle) };
    if !succeeded(result) || handle.is_null() {
        // SAFETY: a map from `allocate`.
        unsafe { (ngx.destroy)(params) };
        let caps = CAPS.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
        tracing::warn!(
            result = %result_text(result),
            output = format_args!("{}x{}", output[0], output[1]),
            "DLSS 5: NGX did not make feature 18 ({caps})"
        );
        *REFUSED.lock().unwrap_or_else(|e| e.into_inner()) = Some((output, with));
        return None;
    }
    tracing::info!(
        output = format_args!("{}x{}", output[0], output[1]),
        scaling_ratio = f32::from_bits(with.0),
        preset = ?(with.1 != u32::MAX).then_some(with.1),
        "DLSS 5: feature 18 made"
    );
    Some(Feature { handle: handle as usize, params: params as usize, output, made_with: with })
}

/// Our texture for an output of `desc` (common layout), made again when the
/// size or format changes.
fn copy_of(device: &ID3D12Device, desc: &D3D12_RESOURCE_DESC) -> Option<ID3D12Resource> {
    let mut copy = COPY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = copy.as_ref() {
        // SAFETY: a live resource.
        let d = unsafe { c.GetDesc() };
        if (d.Width, d.Height, d.Format) == (desc.Width, desc.Height, desc.Format) {
            return Some(c.clone());
        }
    }
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || desc.DepthOrArraySize != 1 || desc.SampleDesc.Count != 1 {
        give_up(format!("the upscaled output is no plain 2D texture ({desc:?})"));
        return None;
    }
    let made_desc = D3D12_RESOURCE_DESC {
        MipLevels: 1,
        Alignment: 0,
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_NONE,
        ..*desc
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture in the common state (layout).
    let result = unsafe {
        device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &made_desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made)
    };
    let made = match (result, made) {
        (Ok(()), Some(t)) => t,
        (result, _) => {
            give_up(format!("no copy of the output ({}x{}, format {}: {result:?})", desc.Width, desc.Height, desc.Format.0));
            return None;
        }
    };
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    *copy = Some(made.clone());
    Some(made)
}

/// What a DLSS evaluation hands on to DLSS 5.
pub(crate) struct Upscaled {
    /// Host textures: the output DLSS wrote, the title's depth and motion vectors.
    pub(crate) output: *mut c_void,
    pub(crate) depth: *mut c_void,
    pub(crate) vectors: *mut c_void,
    pub(crate) render: [u32; 2],
    pub(crate) upscale: [u32; 2],
    pub(crate) vectors_scale: [f32; 2],
    pub(crate) reset: bool,
    pub(crate) depth_inverted: bool,
}

/// The first subresource, as a barrier's range.
const FIRST: [u32; 6] = [0; 6];

/// After a successful DLSS evaluation into `list` (`crate::dlss` `dispatch`):
/// where DLSS 5 is asked for, the feature is evaluated on the upscaled output
/// (module comment). The title's state is set again by its next draw.
pub(crate) fn record(list: &HostList, state: &mut crate::draw::State, up: &Upscaled) {
    if !asked() || GIVEN_UP.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        return;
    }
    let Some(ngx) = crate::dlss::ngx() else { return };
    let Some(host) = crate::host::host() else { return };
    // SAFETY: the host texture of the title's output, alive through this call.
    let Some(output) = (unsafe { ID3D12Resource::from_raw_borrowed(&up.output) }) else { return };
    // SAFETY: a live resource.
    let desc = unsafe { output.GetDesc() };
    let Some(copy) = copy_of(&host.device, &desc) else { return };
    let raw = list.list.as_raw();
    let with = made_with(up.render, up.upscale);
    let feature = {
        let mut slot = FEATURE.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|f| f.output == up.upscale && f.made_with == with) {
            slot.clone()
        } else if *REFUSED.lock().unwrap_or_else(|e| e.into_inner()) == Some((up.upscale, with)) {
            None
        } else {
            crate::cardzones::own(list, "layer: DLSS 5");
            let made = {
                let _held = crate::dlss::lock();
                make(ngx, raw, up.render, up.upscale)
            };
            // NGX's creation may have set state of its own on the list.
            state.after_foreign(list);
            let made = made.map(Arc::new);
            let old = std::mem::replace(&mut *slot, made.clone());
            if let Some(old) = old {
                list.hold(Box::new(old));
            }
            if made.is_none() {
                drop(slot);
                give_up("NGX refused feature 18 (the log says its result above)".to_owned());
            }
            made
        }
    };
    let Some(feature) = feature else { return };
    let location = |texture: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed pointer the location never releases.
        pResource: unsafe { std::mem::transmute_copy(texture) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    };
    let [output_there, output_back] = crate::barriers::around(output, FIRST, LAYOUT_UNORDERED_ACCESS, ACCESS_COPY_SOURCE);
    let [copy_there, copy_back] = crate::barriers::around(&copy, FIRST, LAYOUT_COMMON, ACCESS_COPY_DEST);
    crate::cardzones::own(list, "layer: DLSS 5");
    // SAFETY: an open list; the output, live, and our texture, which the list keeps.
    unsafe {
        crate::barriers::record_textures(&list.list, &[output_there, copy_there]);
        list.list.CopyTextureRegion(&location(&copy), 0, 0, 0, &location(output), None);
        crate::barriers::record_textures(&list.list, &[output_back, copy_back]);
    }
    list.keep(&copy);
    let map = Map { params: feature.params as *mut Params, layout: ngx.layout };
    let reset = up.reset || RESTART.swap(false, Relaxed);
    let (w, h) = (up.upscale[0], up.upscale[1]);
    let (rw, rh) = (up.render[0], up.render[1]);
    let result = {
        let _held = crate::dlss::lock();
        let color = copy.as_raw();
        for (name, res) in [
            (c"DLSSNR.Color", color),
            (c"DLSSNR.Output", up.output),
            (c"DLSSNR.Depth", up.depth),
            (c"DLSSNR.MVec", up.vectors),
            (c"Color", color),
            (c"Output", up.output),
            (c"Depth", up.depth),
            (c"MotionVectors", up.vectors),
        ] {
            map.set_resource(name, res);
        }
        for (prefix, size) in [("Color", [w, h]), ("Output", [w, h]), ("Depth", [rw, rh]), ("MVec", [rw, rh])] {
            for (part, v) in [("BaseX", 0), ("BaseY", 0), ("Width", size[0]), ("Height", size[1])] {
                let name = std::ffi::CString::new(format!("DLSSNR.{prefix}Subrect{part}")).unwrap_or_default();
                map.set_u32(&name, v);
            }
        }
        let scale = up.vectors_scale.map(|s| if s == 0.0 { 1.0 } else { s });
        map.set_f32(c"DLSSNR.MVecScaleX", scale[0]);
        map.set_f32(c"DLSSNR.MVecScaleY", scale[1]);
        map.set_u32(c"DLSSNR.DepthInverted", u32::from(up.depth_inverted));
        map.set_u32(c"DLSSNR.Reset", u32::from(reset));
        map.set_i32(c"Reset", i32::from(reset));
        map.set_u32(c"DLSSNR.Enabled", 1);
        map.set_f32(c"DLSSNR.Intensity", value(INTENSITY).map_or(1.0, |v| v as f32));
        for (knob, name) in [
            (LOCAL_STRUCTURE, c"DLSSNR.LocalStructureStrength"),
            (LOCAL_TONE, c"DLSSNR.LocalToneStrength"),
            (SKIN_STRUCTURE, c"DLSSNR.SkinStructureStrength"),
        ] {
            if let Some(v) = value(knob) {
                map.set_f32(name, v as f32);
            }
        }
        if let Some(v) = value(STYLE) {
            map.set_u32(c"DLSSNR.Style", v as u32);
        }
        if let Some(v) = value(AUTO_MASK) {
            map.set_u32(c"DLSSNR.UseAutoMask", u32::from(v >= 0.5));
        }
        // SAFETY: an open host list, a live feature and its map.
        unsafe { (ngx.evaluate)(raw, feature.handle as *const c_void, map.params, std::ptr::null()) }
    };
    // NGX left the list in a state of its own.
    state.after_foreign(list);
    // The list's run needs the feature: released only after it.
    list.hold(Box::new(feature));
    if succeeded(result) {
        FAILS.store(0, Relaxed);
        if EVALUATED.fetch_add(1, Relaxed) == 0 {
            tracing::info!("DLSS 5: first frame evaluated");
        }
    } else {
        FAILED.fetch_add(1, Relaxed);
        let n = FAILS.fetch_add(1, Relaxed) + 1;
        tracing::warn!(result = %result_text(result), "DLSS 5: an evaluation failed ({n} of {FAILURES} in a row)");
        if n >= FAILURES {
            give_up(format!("{FAILURES} failed evaluations in a row (last {})", result_text(result)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_is_max_by_default_and_the_render_part_for_performance() {
        VALUES[usize::from(QUALITY)].store(NAN, Relaxed);
        assert_eq!(scaling_ratio([1920, 1080], [3840, 2160]), 1.0);
        VALUES[usize::from(QUALITY)].store(0.69f64.to_bits(), Relaxed);
        assert!((scaling_ratio([1920, 1080], [3840, 2160]) - 0.69).abs() < 1e-6);
        VALUES[usize::from(QUALITY)].store(QUALITY_RENDER.to_bits(), Relaxed);
        assert_eq!(scaling_ratio([1920, 1080], [3840, 2160]), 0.5);
        VALUES[usize::from(QUALITY)].store(NAN, Relaxed);
    }
}

/// A result code as a message shows it (VODKA's `dlss` names none).
fn result_text(result: u32) -> String {
    format!("{result:#x}")
}

/// A feature's `FeatureInitResult` capability parameter as a message shows it.
fn init_result_text(init_result: Option<i32>) -> String {
    init_result.map_or("not given".to_owned(), |result| result_text(result as u32))
}
