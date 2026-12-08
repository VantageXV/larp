//! The story menu: a mod menu for the single-player game, build 1.0.2.1
//! only, drawn in the overlay's side panel (`larp_gpu::overlay::show_side`).
//!
//! F4 opens and closes it (on a pad: right shoulder + d-pad left); the arrow
//! keys or the numpad move, Enter or numpad 5 selects, Esc or numpad 0 goes
//! back (on a pad: the d-pad, A and B). While it is open those keys and
//! buttons are not given to the title; everything else is, so the player can
//! still walk and drive.
//!
//! - Player: god mode, never wanted, heal, police or everyone ignoring the
//!   player, no ragdoll, infinite clip, seatbelt, invisible.
//! - Vehicles: every vehicle model of the game by class, each shown as a
//!   live 3D preview in front of the player while the cursor rests on it
//!   (turning, frozen, locked), with its variants (the presets the game
//!   applies to base cars: police, taxi and others), spawned with Enter; the
//!   current vehicle's repair, cleaning, flip, boost, locks, indestructible
//!   mode and deletion.
//! - World: hour, frozen time, weather, game speed, traffic and pedestrians.
//! - Teleport: to the map's waypoint, and positions saved for the session.
//! - Jason's garage: the car the player is in made Jason's personal vehicle
//!   through the story's own scripts ([`garage`], [`script`]), after a
//!   second press to confirm; its steps run on the main story's script,
//!   which owns the garage.
//!
//! Off with `LARP_MODMENU=0`. The menu never saves the game; vehicles it
//! makes are left to the game like any car, and a garage swap lasts only if
//! the player saves afterwards.
//!
//! How it reaches the game ([`game`]): the title's `PLAYER_PED_ID` command
//! is detoured, and on one script thread, once a frame, the menu calls the
//! title's own script commands ([`natives`]) as a script would.
//!
//! Credits: command ids, addresses and argument layouts from the ScriptHook VI
//! native database (modpapi/scripthook-vi, CC BY 4.0); the vehicle creation
//! recipe from vicehook (MIT); the vehicle list from the ScriptHook VI
//! trainer's `trainer_models.inc`, and the garage swap (its service and
//! item lookups) and script calls from ScriptHook VI (GPL-3.0-or-later);
//! variant names from the ScriptHook VI native database's
//! `vehicle_presets.tsv` (CC BY 4.0). See `docs/story-menu.md`.

mod game;
mod garage;
mod menu;
mod models;
mod names;
mod natives;
mod script;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use larp_gpu::overlay::{self, Panel};

use menu::action;

/// The first 16 hex digits of build 1.0.2.1's BLAKE3 hash.
const BUILD_1_0_2_1: &str = "b99f876b74d4a77f";
/// `PLAYER_PED_ID`'s first instructions (`push rsi; push rdi; push rbx;
/// sub rsp, 30h`), displaced by the detour.
const PLAYER_PED_ID_ENTRY: [u8; 7] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30];
/// Jason's character hash (`VI_GET_PLAYER_CHARACTER_HASH`).
const JASON: u32 = 0x072B_3FF4;
/// Positions kept by "Save this position".
const SAVED_PLACES: usize = 8;

/// Whether the menu is installed (the detour placed).
static INSTALLED: AtomicBool = AtomicBool::new(false);
/// Whether the preset records are written to the log (`LARP_MODMENU_DUMP=0` turns it off).
static DUMP_PRESETS: AtomicBool = AtomicBool::new(true);
/// Whether the garage swap can run: its commands found and the title's
/// script call as expected (turned off for the run if a script call fails).
static GARAGE_READY: AtomicBool = AtomicBool::new(false);

/// What the menu holds on, read by the game side each frame.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wants {
    god: bool,
    never_wanted: bool,
    police_ignore: bool,
    everyone_ignore: bool,
    no_ragdoll: bool,
    infinite_clip: bool,
    seatbelt: bool,
    invisible: bool,
    freeze_time: bool,
    /// 1 is the game's own speed.
    time_scale: f32,
    /// Density multipliers (1: the game's own).
    traffic: f32,
    peds: f32,
    vehicle_god: bool,
    spawn_inside: bool,
    preview_on: bool,
    replace_last: bool,
    /// The model (and variant) to show as the preview.
    preview: Option<(usize, Option<u32>)>,
}

impl Default for Wants {
    fn default() -> Self {
        Wants {
            god: false,
            never_wanted: false,
            police_ignore: false,
            everyone_ignore: false,
            no_ragdoll: false,
            infinite_clip: false,
            seatbelt: false,
            invisible: false,
            freeze_time: false,
            time_scale: 1.0,
            traffic: 1.0,
            peds: 1.0,
            vehicle_god: false,
            spawn_inside: true,
            preview_on: true,
            replace_last: false,
            preview: None,
        }
    }
}

/// Something the menu asked the game side to do once.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Command {
    Heal,
    ClearWanted,
    Spawn { model: usize, preset: Option<u32> },
    Repair,
    Clean,
    Flip,
    Boost,
    Stop,
    Lock(bool),
    KeepIt,
    DeleteVehicle,
    SetHour(u32),
    SetWeather(u32),
    ClearWeather,
    ToWaypoint,
    SavePlace,
    GoToPlace(usize),
    GarageSwap,
}

/// What the game side tells the menu each frame.
#[derive(Debug, Clone, Copy)]
struct Report {
    in_vehicle: bool,
    jason: bool,
}

fn menu() -> MutexGuard<'static, menu::Menu> {
    static MENU: LazyLock<Mutex<menu::Menu>> = LazyLock::new(|| Mutex::new(menu::Menu::default()));
    MENU.lock().unwrap_or_else(|e| e.into_inner())
}

/// The game side's turn: what it found, and what the menu wants of it.
fn exchange(report: Report) -> (Wants, Vec<Command>) {
    let mut m = menu();
    m.in_vehicle = report.in_vehicle;
    m.jason = report.jason;
    m.live = true;
    let mut wants = m.wants;
    wants.preview = m.pointed();
    (wants, std::mem::take(&mut m.commands))
}

/// The status line under the menu's rows.
fn status(text: &str) {
    let mut m = menu();
    if m.status != text {
        m.status = text.to_string();
    }
}

/// The variants found for a model: the ones its vehicles list, then the
/// game's other presets for it (police, mission and one-off builds), which
/// the list leaves out.
fn presets(model: usize, list: Vec<u32>) {
    menu().presets.insert(model, with_named(model, list));
}

/// `list` and, after it, the named presets whose id names `model`'s model.
fn with_named(model: usize, mut list: Vec<u32>) -> Vec<u32> {
    let name = models::MODELS[model].name;
    for &(hash, _, of) in names::PRESET_NAMES {
        if of == name && !list.contains(&hash) {
            list.push(hash);
        }
    }
    list
}

fn saved_places(list: Vec<[f32; 3]>) {
    menu().saved = list;
}

fn report_broken() {
    menu().broken = true;
}

/// Whether models of the class are offered (trains run on their own tracks).
fn spawnable_class(class: &str) -> bool {
    class != "Rail"
}

fn preset_names() -> std::collections::HashMap<u32, &'static str> {
    names::PRESET_NAMES.iter().map(|&(hash, name, _)| (hash, name)).collect()
}

/// Places the detour that runs the menu's work, if the image at `base` is
/// build 1.0.2.1 (by its BLAKE3 hash) and the commands it calls are where
/// they should be.
///
/// # Safety
/// `base` is the mapped title image; no title thread runs yet.
pub unsafe fn install(blake3_hex: &str, base: usize) {
    if std::env::var("LARP_MODMENU").is_ok_and(|v| v.trim() == "0") {
        tracing::info!("story menu: off (LARP_MODMENU=0)");
        return;
    }
    if !blake3_hex.starts_with(BUILD_1_0_2_1) {
        tracing::info!("story menu: not offered (it is made for build 1.0.2.1)");
        return;
    }
    DUMP_PRESETS.store(!std::env::var("LARP_MODMENU_DUMP").is_ok_and(|v| v.trim() == "0"), Ordering::Relaxed);
    // SAFETY: the mapped build 1.0.2.1 image.
    let missing = unsafe { natives::resolve(base) };
    if !missing.is_empty() {
        tracing::warn!(?missing, "story menu: commands not where expected; the options using them do nothing");
    }
    if !natives::has(natives::N::PlayerPedId) {
        tracing::warn!("story menu: not installed (PLAYER_PED_ID is not where expected)");
        return;
    }
    game::BASE.store(base, Ordering::Relaxed);
    // SAFETY: the mapped image.
    let garage = natives::has(natives::N::DecorGetInt) && unsafe { script::usable(base) };
    GARAGE_READY.store(garage, Ordering::Relaxed);
    if !garage {
        tracing::info!("story menu: garage swap not available (its command or the script call is not as expected)");
    }
    let target = natives::address(natives::N::PlayerPedId);
    // SAFETY: the handler's first instructions are whole, hold no relative
    // operand and no branch targets them (its cold block jumps back past
    // them); the bytes are compared before anything is written, and no
    // title thread runs yet.
    match unsafe {
        larp_loader::detour(
            target,
            &PLAYER_PED_ID_ENTRY,
            &[],
            game::player_ped_id as *const () as usize,
            &game::PLAYER_PED_ORIGINAL,
        )
    } {
        Ok(()) => {
            INSTALLED.store(true, Ordering::Relaxed);
            tracing::info!(
                commands = natives::count_found(),
                "story menu: installed (F4, or right shoulder + d-pad left on a pad)"
            );
        }
        Err(e) => tracing::warn!("story menu: not installed ({e})"),
    }
}

/// Keys and pad buttons the menu takes from a poll: the title does not get them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Taken {
    pub(crate) keys: Vec<u8>,
    pub(crate) buttons: u32,
}

/// Virtual keys and what they do in the menu.
const F4: u8 = 0x73;
const KEYS: [(u8, u32); 13] = [
    (F4, action::TOGGLE),
    (0x26, action::UP),
    (0x68, action::UP),
    (0x28, action::DOWN),
    (0x62, action::DOWN),
    (0x25, action::LEFT),
    (0x64, action::LEFT),
    (0x27, action::RIGHT),
    (0x66, action::RIGHT),
    (0x0D, action::SELECT),
    (0x65, action::SELECT),
    (0x1B, action::BACK),
    (0x60, action::BACK),
];
/// Pad buttons (`gameinput`'s bits) and what they do while the menu is open.
const PAD_A: u32 = 0x4;
const PAD_B: u32 = 0x8;
const PAD_UP: u32 = 0x40;
const PAD_DOWN: u32 = 0x80;
const PAD_LEFT: u32 = 0x100;
const PAD_RIGHT: u32 = 0x200;
const PAD_RIGHT_SHOULDER: u32 = 0x800;
const PAD: [(u32, u32); 6] = [
    (PAD_UP, action::UP),
    (PAD_DOWN, action::DOWN),
    (PAD_LEFT, action::LEFT),
    (PAD_RIGHT, action::RIGHT),
    (PAD_A, action::SELECT),
    (PAD_B, action::BACK),
];
const PAD_MENU: u32 = PAD_UP | PAD_DOWN | PAD_LEFT | PAD_RIGHT | PAD_A | PAD_B;
/// The pad's toggle: right shoulder and d-pad left together.
const PAD_CHORD: u32 = PAD_RIGHT_SHOULDER | PAD_LEFT;
const DIRECTIONS: u32 = action::UP | action::DOWN | action::LEFT | action::RIGHT;
/// A direction held repeats after this, then at this pace.
const REPEAT_AFTER: Duration = Duration::from_millis(350);
const REPEAT_EVERY: Duration = Duration::from_millis(90);

#[derive(Default)]
struct Input {
    /// Actions held at the last poll.
    held: u32,
    /// The direction repeating and when it repeats next.
    repeat: Option<(u32, Instant)>,
    /// Held when the menu closed: not given to the title until released.
    sticky_keys: Vec<u8>,
    sticky_buttons: u32,
    /// The panel shown.
    shown: Option<Panel>,
}

/// The menu's share of a poll of the host's input (`gameinput`): the virtual
/// keys held and the pads' buttons. Returns what the title is not to get.
pub(crate) fn input(keys: &[u8], buttons: u32) -> Taken {
    if !INSTALLED.load(Ordering::Relaxed) {
        return Taken::default();
    }
    static INPUT: LazyLock<Mutex<Input>> = LazyLock::new(|| Mutex::new(Input::default()));
    let mut st = INPUT.lock().unwrap_or_else(|e| e.into_inner());
    let settings_open = crate::settings::is_open();
    let mut m = menu();
    let was_open = m.open;
    let chord = buttons & PAD_CHORD == PAD_CHORD;
    let mut held = KEYS.iter().filter(|(vk, _)| keys.contains(vk)).fold(0, |all, (_, a)| all | a);
    if chord {
        held |= action::TOGGLE;
    } else if m.open {
        held |= PAD.iter().filter(|(bit, _)| buttons & bit != 0).fold(0, |all, (_, a)| all | a);
    }
    let pressed = held & !st.held;
    st.held = held;
    if !settings_open {
        if pressed & action::TOGGLE != 0 {
            m.press(action::TOGGLE);
            st.repeat = None;
        } else if m.open {
            for a in [action::UP, action::DOWN, action::LEFT, action::RIGHT, action::SELECT, action::BACK] {
                if pressed & a != 0 {
                    m.press(a);
                }
            }
            let now = Instant::now();
            st.repeat = match st.repeat {
                Some((a, next)) if held & a != 0 => {
                    if now >= next {
                        m.press(a);
                        Some((a, now + REPEAT_EVERY))
                    } else {
                        Some((a, next))
                    }
                }
                _ => {
                    let first = pressed & DIRECTIONS;
                    (first != 0).then(|| (1 << first.trailing_zeros(), now + REPEAT_AFTER))
                }
            };
        }
    }
    let mut taken = Taken::default();
    if keys.contains(&F4) {
        taken.keys.push(F4);
    }
    if m.open && !settings_open {
        taken.keys.extend(KEYS.iter().map(|&(vk, _)| vk).filter(|vk| *vk != F4 && keys.contains(vk)));
        taken.buttons |= buttons & PAD_MENU;
    }
    if chord {
        taken.buttons |= PAD_CHORD;
    }
    if was_open && !m.open {
        st.sticky_keys = KEYS.iter().map(|&(vk, _)| vk).filter(|vk| keys.contains(vk)).collect();
        st.sticky_buttons = buttons & (PAD_MENU | PAD_CHORD);
    }
    st.sticky_keys.retain(|vk| keys.contains(vk));
    st.sticky_buttons &= buttons;
    for &vk in &st.sticky_keys {
        if !taken.keys.contains(&vk) {
            taken.keys.push(vk);
        }
    }
    taken.buttons |= st.sticky_buttons;
    if m.open {
        let panel = m.panel();
        if st.shown.as_ref() != Some(&panel) {
            overlay::show_side(panel.clone());
            st.shown = Some(panel);
        }
    } else if st.shown.take().is_some() {
        overlay::hide_side();
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MurmurHash3 x64 128 (seed 0), the low 64 bits: the title's model keys.
    fn model_key(name: &str) -> u64 {
        let data = name.to_ascii_lowercase().into_bytes();
        let (c1, c2) = (0x87C3_7B91_1142_53D5u64, 0x4CF5_AD43_2745_937Fu64);
        let (mut h1, mut h2) = (0u64, 0u64);
        let blocks = data.len() / 16;
        for i in 0..blocks {
            let k1 = u64::from_le_bytes(data[i * 16..i * 16 + 8].try_into().unwrap());
            let k2 = u64::from_le_bytes(data[i * 16 + 8..i * 16 + 16].try_into().unwrap());
            h1 ^= k1.wrapping_mul(c1).rotate_left(31).wrapping_mul(c2);
            h1 = h1.rotate_left(27).wrapping_add(h2).wrapping_mul(5).wrapping_add(0x52DC_E729);
            h2 ^= k2.wrapping_mul(c2).rotate_left(33).wrapping_mul(c1);
            h2 = h2.rotate_left(31).wrapping_add(h1).wrapping_mul(5).wrapping_add(0x3849_5AB5);
        }
        let tail = &data[blocks * 16..];
        let (mut k1, mut k2) = (0u64, 0u64);
        for (i, &byte) in tail.iter().enumerate() {
            if i < 8 {
                k1 |= (byte as u64) << (8 * i);
            } else {
                k2 |= (byte as u64) << (8 * (i - 8));
            }
        }
        if tail.len() > 8 {
            h2 ^= k2.wrapping_mul(c2).rotate_left(33).wrapping_mul(c1);
        }
        if !tail.is_empty() {
            h1 ^= k1.wrapping_mul(c1).rotate_left(31).wrapping_mul(c2);
        }
        let len = data.len() as u64;
        h1 ^= len;
        h2 ^= len;
        h1 = h1.wrapping_add(h2);
        h2 = h2.wrapping_add(h1);
        let fmix = |mut k: u64| {
            k ^= k >> 33;
            k = k.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
            k ^= k >> 33;
            k = k.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
            k ^ (k >> 33)
        };
        h1 = fmix(h1);
        h2 = fmix(h2);
        h1.wrapping_add(h2)
    }

    #[test]
    fn every_model_key_is_its_names_hash() {
        // The player's model key (vicehook's docs) checks the hash itself.
        assert_eq!(model_key("player_zero"), model_key("PLAYER_ZERO"));
        for m in models::MODELS.iter() {
            assert_eq!(model_key(m.name), m.key, "{}", m.name);
        }
    }

    #[test]
    fn every_model_has_a_known_class_and_a_label() {
        for m in models::MODELS.iter() {
            assert!(models::CLASSES.contains(&m.class), "{}: {}", m.name, m.class);
            assert!(!m.label.is_empty() && !m.name.is_empty());
        }
        assert!(models::MODELS.iter().any(|m| m.name == "tempesta"));
    }

    #[test]
    fn keys_are_taken_only_while_the_menu_is_open() {
        INSTALLED.store(true, Ordering::Relaxed);
        // Closed: arrows go to the title; F4 never does.
        let t = input(&[0x26], 0);
        assert!(t.keys.is_empty());
        let t = input(&[F4], 0);
        assert_eq!(t.keys, vec![F4]);
        assert!(menu().open);
        let t = input(&[], 0);
        assert!(t.keys.is_empty());
        let t = input(&[0x28], PAD_A);
        assert_eq!(t.keys, vec![0x28]);
        assert_eq!(t.buttons, PAD_A);
        // Closed with Esc at the top page: Esc stays taken until released.
        let _ = input(&[], 0);
        while menu().open {
            let _ = input(&[0x1B], 0);
            let _ = input(&[], 0);
        }
        let _ = input(&[F4], 0);
        let _ = input(&[], 0);
        assert!(menu().open);
        let _ = input(&[0x1B], 0);
        let t = input(&[0x1B], 0);
        assert!(!menu().open);
        assert_eq!(t.keys, vec![0x1B]);
        let t = input(&[], 0);
        assert!(t.keys.is_empty());
        INSTALLED.store(false, Ordering::Relaxed);
    }

    #[test]
    fn preset_names_are_one_a_hash_and_named_from_their_ids() {
        let names = preset_names();
        assert_eq!(names.len(), names::PRESET_NAMES.len(), "one name a preset");
        let police = menu::joaat("VEHICLEPRESET_TEMPESTA_EXCON_POLICE_OCEANBEACH_PRESET1");
        assert_eq!(names.get(&police), Some(&"Valiant Tempesta (police)"));
        assert!(names.values().all(|n| !n.trim().is_empty()));
    }

    #[test]
    fn a_models_named_presets_follow_the_ones_its_vehicles_list() {
        let tempesta = models::MODELS.iter().position(|m| m.name == "tempesta").expect("in the list");
        let police = menu::joaat("VEHICLEPRESET_TEMPESTA_EXCON_POLICE_OCEANBEACH_PRESET1");
        let gold = menu::joaat("VEHICLEPRESET_TEMPESTA_AMB_STOLENBLING_PRESET1");
        let list = with_named(tempesta, vec![0x015C_91B5, gold]);
        assert_eq!(list[..2], [0x015C_91B5, gold]);
        assert!(list.contains(&police));
        assert_eq!(list.len(), 5, "the four named Tempestas, the listed one once");
        assert!(names::PRESET_NAMES.iter().all(|&(_, _, of)| models::MODELS.iter().any(|m| m.name == of)));
    }
}
