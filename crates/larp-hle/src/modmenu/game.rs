//! The story menu's game side: what runs inside the title's script threads.
//!
//! The title's `PLAYER_PED_ID` command is detoured: scripts call it many
//! times a frame, from their own threads, with a script running. Before the
//! command runs as it was, one OS thread (the first to call it once the world
//! runs, [`visit`]) does the menu's work for the frame ([`tick`]): the
//! options held on, what the menu asked for, the preview vehicle and the
//! vehicles being made. Everything here calls the title's own commands
//! ([`super::natives`]) as a script would, in the script that called
//! `PLAYER_PED_ID`.
//!
//! Vehicles are made the way the title's scripts make them: an asynchronous
//! creation task (`VI_CREATE_VEHICLE_ASYNC`), held by a strong handle while it
//! runs and released once it is done. Recipe from vicehook (MIT): the cells,
//! the task type the calling program must import, the pin and release
//! functions and the task's fields.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use super::natives::{self, Context, N};
use super::{Command, Report, Wants, models};

/// `GET_FRAME_COUNT`'s counter.
const FRAME_COUNT: usize = 0x0ABB_EF44;
/// In the title's TLS block: the script thread running (the calling
/// program's context) and the strong-handle table of this OS thread.
pub(super) const TLS_SCRIPT: usize = 0x1478;
const TLS_HANDLES: usize = 0x1470;
/// The creation task's type (the calling program imports it).
const VEHICLE_TASK: u64 = 0xB160_382E_3F59_FF92;
/// Takes a strong handle on a task (`rcx` the holder, `rdx` the task), and
/// drops it (`rcx` the holder, `rdx` 0); never before the task is done.
const PIN: usize = 0x0381_A110;
const UNPIN: usize = 0x0205_D410;
/// A task's state byte (3 running, 5 done), its error and its entity.
const TASK_STATE: usize = 0x12;
const TASK_DONE: u8 = 5;
const TASK_ERROR: usize = 0x20;
const TASK_ENTITY: usize = 0x28;
/// Frames a creation may take before it is given up (and its handle kept).
const TASK_FRAMES: u32 = 300;
/// The commands' lock (recursive), held around the internal calls below
/// as the commands hold it.
const COMMAND_LOCK: usize = 0x0AAD_44E0;
const LOCK: usize = 0x0000_4B40;
const UNLOCK: usize = 0x04D9_DAB0;
/// A vehicle reference to the vehicle (`rcx` the 16-byte reference).
const VEHICLE_OF: usize = 0x00D3_5050;
/// The vehicle's id for its components, and the components' table.
const VEHICLE_ID: usize = 0x9C;
const COMP_STRIDE: usize = 0x0ABB_DFE4;
const COMP_MAP: usize = 0x0ABB_DFF0;
const COMP_TABLE: usize = 0x0ABB_E000;
/// In the vehicle's model component: the key of its presets.
const PRESET_KEY: usize = 0x2E0;
/// The registry of presets by model (records at the data heap + offset).
const MODEL_PRESETS: usize = 0x0A92_2F20;
const DATA_HEAP: usize = 0x0AB8_3EC0;
/// A frame with the menu open in which the preview is wanted for this long
/// (frames) before it is made: scrolling makes none.
const PREVIEW_SETTLE: u32 = 12;
/// How high a preview's origin stands over the ground until its own is read.
const PREVIEW_LIFT: f32 = 0.6;
/// How far behind the player the gameplay camera usually is: the preview
/// stands this much further from the camera than [`preview_distance`].
const CAMERA_BEHIND: f32 = 4.0;
/// Frames after a spawn at which it is checked again for being under the ground.
const GROUND_CHECKS: [u32; 2] = [20, 90];
/// How far ahead of the player the preview stands, by class.
fn preview_distance(class: &str) -> f32 {
    match class {
        "Plane" => 24.0,
        "Helicopter" => 15.0,
        "Industrial" | "Commercial" | "Military" | "Boat" => 11.0,
        _ => 7.5,
    }
}

/// The image (0 until installed).
pub(super) static BASE: AtomicUsize = AtomicUsize::new(0);
/// `PLAYER_PED_ID` as it was.
pub(super) static PLAYER_PED_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// The OS thread doing the menu's work, and the last frame it did.
static ELECTED: AtomicU32 = AtomicU32::new(0);
static ELECTED_FRAME: AtomicU32 = AtomicU32::new(0);
/// The last frame worked.
static WORKED: AtomicU32 = AtomicU32::new(u32::MAX);
/// Set if the menu's work panicked: it is not done again.
static BROKEN: AtomicBool = AtomicBool::new(false);
/// Set while a garage swap waits for the main story's script, which runs
/// its steps ([`story_visit`]) on whichever OS thread runs that script.
static GARAGE_WAITING: AtomicBool = AtomicBool::new(false);
/// The scripts (root program name hashes) that called in while a garage
/// swap waited, logged if the main story's never did.
static SEEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());
const MOST_SEEN: usize = 32;
/// Frames a thread may skip before another takes the work over.
const ELECTION_FRAMES: u32 = 120;

thread_local! {
    /// Inside the menu's work on this thread (its own calls are not visits).
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

/// In place of `PLAYER_PED_ID`'s handler.
///
/// # Safety
/// Called by the title's script threads with the command's context.
pub(super) unsafe extern "C" fn player_ped_id(context: *mut Context) {
    // SAFETY: the title passes its context.
    let probe = unsafe { (*context).argc } < 0;
    if !probe && crate::WORLD_STARTED.load(Ordering::Relaxed) && !BROKEN.load(Ordering::Relaxed) {
        INSIDE.with(|inside| {
            if !inside.get() {
                inside.set(true);
                let worked = std::panic::catch_unwind(|| {
                    // SAFETY: a script thread, inside a command call.
                    unsafe { visit() }
                });
                if worked.is_err() {
                    BROKEN.store(true, Ordering::Relaxed);
                    tracing::error!("story menu: its work panicked; it does nothing more this run");
                    super::report_broken();
                }
                inside.set(false);
            }
        });
    }
    // SAFETY: the handler as it was, with the title's context.
    let original: unsafe extern "C" fn(*mut Context) =
        unsafe { std::mem::transmute(PLAYER_PED_ORIGINAL.load(Ordering::Relaxed)) };
    unsafe { original(context) }
}

pub(super) fn base() -> usize {
    BASE.load(Ordering::Relaxed)
}

/// A plausible address of the process's (not null, not kernel).
pub(super) fn plausible(at: usize) -> bool {
    (0x1_0000..0x7FFF_FFFF_0000).contains(&at)
}

/// Reads a `T` at `at`, or `None` if `at` is not plausible.
///
/// # Safety
/// `at`, if plausible, holds a readable `T` (the title's structures, read as it reads them).
pub(super) unsafe fn read<T: Copy>(at: usize) -> Option<T> {
    // SAFETY: the caller's contract.
    plausible(at).then(|| unsafe { (at as *const T).read_unaligned() })
}

/// Reads a `T` (a plain integer) at `at` through the kernel: `None` if `at`
/// is not plausible or not readable, an unmapped page reported rather than
/// faulted on. For pointers found in script data, which may be stale.
pub(super) fn peek<T: Copy>(at: usize) -> Option<T> {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    if !plausible(at) {
        return None;
    }
    let mut value = std::mem::MaybeUninit::<T>::uninit();
    let mut done = 0usize;
    // SAFETY: the kernel checks the source and writes at most the value's
    // size into it, saying how much.
    let ok = unsafe {
        ReadProcessMemory(GetCurrentProcess(), at as *const _, value.as_mut_ptr().cast(), size_of::<T>(), &mut done)
    };
    // SAFETY: all of it written; any bit pattern is a plain integer.
    (ok != 0 && done == size_of::<T>()).then(|| unsafe { value.assume_init() })
}

/// The calling thread's TLS block of the title's.
fn tls_block() -> usize {
    let array: usize;
    // SAFETY: reads the TEB's pointer to the calling thread's TLS array.
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(nostack, readonly, preserves_flags)) };
    if array == 0 {
        return 0;
    }
    let index = larp_loader::title_tls_index().unwrap_or(0) as usize;
    // SAFETY: the array has a slot for every TLS index of the process.
    unsafe { ((array + index * 8) as *const usize).read() }
}

/// The game's work for this visit, on the one thread chosen for it.
///
/// # Safety
/// A script thread, inside a command call.
unsafe fn visit() {
    let base = base();
    // SAFETY: the counter is a global of the image.
    let frame = unsafe { ((base + FRAME_COUNT) as *const u32).read_volatile() };
    if GARAGE_WAITING.load(Ordering::Relaxed) {
        // SAFETY: as this function's.
        unsafe { story_visit() };
    }
    // SAFETY: plain call.
    let me = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    let elected = ELECTED.load(Ordering::Relaxed);
    if elected != me {
        let idle = frame.wrapping_sub(ELECTED_FRAME.load(Ordering::Relaxed));
        if elected != 0 && idle < ELECTION_FRAMES {
            return;
        }
        let Some(mut game) = try_game() else { return };
        if ELECTED.compare_exchange(elected, me, Ordering::Relaxed, Ordering::Relaxed).is_err() {
            return;
        }
        tracing::info!(thread = me, "story menu: works on this script thread");
        // Handles held by the thread before are its own: they are dropped, not read.
        game.abandon();
    }
    ELECTED_FRAME.store(frame, Ordering::Relaxed);
    let block = tls_block();
    // SAFETY: the block's script field, read as the title reads it.
    if block == 0 || unsafe { read::<usize>(block + TLS_SCRIPT) }.unwrap_or(0) == 0 {
        return;
    }
    // Busy with a garage step on another OS thread: a later visit does it.
    let Some(mut game) = try_game() else { return };
    let first = WORKED.swap(frame, Ordering::Relaxed) != frame;
    if first {
        // SAFETY: as this function's.
        unsafe { game.tick(frame, block) };
    } else {
        // Another script of the frame: one whose program imports the task's
        // type may start what is waiting for it.
        // SAFETY: as this function's.
        unsafe { game.start_creation(frame, block) };
    }
}

/// A visit from the main story's script while a garage swap waits for it:
/// the swap's step, on that script (its scripts own Jason's garage).
///
/// # Safety
/// As [`visit`].
unsafe fn story_visit() {
    let block = tls_block();
    if block == 0 {
        return;
    }
    // SAFETY: the calling thread's block, and the script running on it.
    let story = unsafe { super::script::running(block).and_then(|t| super::script::root_name(t)) };
    if story != Some(super::garage::MAIN_STORY) {
        if let Some(name) = story
            && let Ok(mut seen) = SEEN.try_lock()
            && seen.len() < MOST_SEEN
            && !seen.contains(&name)
        {
            seen.push(name);
        }
        return;
    }
    // Busy on another OS thread (the frame's work): the next visit does it.
    let Some(mut game) = try_game() else { return };
    // SAFETY: as this function's, `block` the calling thread's.
    unsafe { game.step_garage(block) };
}

static GAME: std::sync::LazyLock<Mutex<Game>> = std::sync::LazyLock::new(|| Mutex::new(Game::default()));

/// The game side's state, unless another OS thread has it: script threads
/// never wait on each other here.
fn try_game() -> Option<std::sync::MutexGuard<'static, Game>> {
    match GAME.try_lock() {
        Ok(game) => Some(game),
        Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

/// An entity reference (two cells).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Ent(pub(super) [u64; 2]);

impl Ent {
    fn is_null(&self) -> bool {
        self.0 == [0; 2]
    }
}

fn b(v: bool) -> u64 {
    v as u64
}

fn f(v: f32) -> u64 {
    v.to_bits() as u64
}

fn vec3(x: f32, y: f32, z: f32) -> [u64; 2] {
    [x.to_bits() as u64 | (y.to_bits() as u64) << 32, z.to_bits() as u64]
}

fn ret_f32(cell: u64) -> f32 {
    f32::from_bits(cell as u32)
}

fn ret_vec3(r: [u64; 4]) -> [f32; 3] {
    [f32::from_bits(r[0] as u32), f32::from_bits((r[0] >> 32) as u32), f32::from_bits(r[1] as u32)]
}

/// A call of `n` with an entity first and `rest` after it.
///
/// # Safety
/// As [`natives::call`].
unsafe fn on(n: N, e: Ent, rest: &[u64]) -> [u64; 4] {
    let mut args = [0u64; 16];
    args[0] = e.0[0];
    args[1] = e.0[1];
    args[2..2 + rest.len()].copy_from_slice(rest);
    // SAFETY: forwarded.
    unsafe { natives::call(n, &args[..2 + rest.len()]) }
}

/// A position and heading.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Place {
    pub(super) at: [f32; 3],
    pub(super) heading: f32,
}

/// What a creation is for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Purpose {
    Preview { model: usize },
    Drive { model: usize, preset: Option<u32>, inside: bool },
}

/// A vehicle asked for and not yet started (no script of the frame
/// imported the task's type so far).
#[derive(Debug, Clone, Copy)]
struct Asked {
    purpose: Purpose,
    place: Place,
    since: u32,
}

/// A creation running: its strong handle.
#[derive(Debug)]
struct Running {
    purpose: Purpose,
    holder: [u64; 4],
    since: u32,
}

/// The preview vehicle.
#[derive(Debug, Clone, Copy)]
struct Preview {
    model: usize,
    entity: Ent,
    preset: Option<u32>,
    heading: f32,
    /// How far the vehicle's origin stands above the ground when on its wheels.
    lift: f32,
}

/// A teleport waiting for the ground to load under the target.
#[derive(Debug, Clone, Copy)]
struct Landing {
    entity: Ent,
    x: f32,
    y: f32,
    fallback_z: f32,
    back: [f32; 3],
    since: u32,
}

#[derive(Default)]
struct Applied {
    god: bool,
    never_wanted: bool,
    max_wanted: Option<i32>,
    police_ignore: bool,
    everyone_ignore: bool,
    no_ragdoll: bool,
    infinite_clip: bool,
    seatbelt: bool,
    invisible: bool,
    freeze_time: bool,
    /// The time scale set (`None`: the title's own).
    time_scale: Option<f32>,
    vehicle_god: Option<Ent>,
}

#[derive(Default)]
struct Game {
    applied: Applied,
    asked: Option<Asked>,
    running: Option<Running>,
    preview: Option<Preview>,
    /// The preview wanted and since which frame.
    wanted: Option<((usize, Option<u32>), u32)>,
    /// A preview not to make again until the menu points elsewhere (the one just driven away).
    spent: Option<(usize, Option<u32>)>,
    last_spawned: Option<Ent>,
    /// A vehicle just spawned, checked again for being under the ground, and since which frame.
    grounding: Option<(Ent, u32, usize)>,
    landing: Option<Landing>,
    saved: Vec<Place>,
    /// Presets by model key, as read from a vehicle of the model.
    presets: HashMap<u64, Vec<u32>>,
    /// A garage swap under way.
    garage: Option<super::garage::Job>,
}

impl Game {
    /// Drops what the thread before held: its handles are not ours to read.
    fn abandon(&mut self) {
        if let Some(r) = self.running.take() {
            tracing::warn!(?r.purpose, "story menu: a vehicle being made is left to the title (the work moved threads)");
        }
    }

    /// The frame's work.
    ///
    /// # Safety
    /// A script thread, inside a command call; `block` its TLS block.
    unsafe fn tick(&mut self, frame: u32, block: usize) {
        // SAFETY: (all calls below) as this function's.
        let me = unsafe { player_ped() };
        if me.is_null() || unsafe { !exists(me) } {
            return;
        }
        let vehicle = unsafe { vehicle_of(me) };
        // SAFETY: as above.
        let jason = unsafe { natives::call(N::GetPlayerCharacterHash, &[player_index()]) }[0] as u32 == super::JASON;
        let (wants, commands) = super::exchange(Report { in_vehicle: vehicle.is_some(), jason });
        unsafe {
            self.hold(&wants, me, vehicle);
            for command in commands {
                self.run(command, &wants, me, vehicle, jason, frame);
            }
            // The swap's steps run on the main story's script ([`story_visit`]);
            // here it is only given up if that script never comes.
            if let Some(job) = &self.garage
                && super::garage::overdue(job)
            {
                let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
                let seen: Vec<String> = seen.iter().map(|h| format!("{h:#010x}")).collect();
                tracing::info!(?seen, "story menu: scripts that called in while the garage swap waited");
                self.set_garage(None);
            }
            self.land(frame);
            self.check_grounding(frame);
            self.finish_creation(frame, block, &wants, me);
            self.keep_preview(frame, &wants, me);
            self.start_creation(frame, block);
        }
    }

    /// The garage swap under way (`None`: none), and whether the main
    /// story's script is waited for.
    fn set_garage(&mut self, job: Option<super::garage::Job>) {
        if job.is_some() {
            SEEN.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        GARAGE_WAITING.store(job.is_some(), Ordering::Relaxed);
        self.garage = job;
    }

    /// A step of the garage swap, on the main story's script.
    ///
    /// # Safety
    /// As [`Game::tick`], the script running the main story's.
    unsafe fn step_garage(&mut self, block: usize) {
        let Some(job) = self.garage.as_mut() else {
            GARAGE_WAITING.store(false, Ordering::Relaxed);
            return;
        };
        if !super::garage::due(job) {
            return;
        }
        // SAFETY: (all calls below) as this function's.
        let me = unsafe { player_ped() };
        let vehicle = if me.is_null() || unsafe { !exists(me) } { None } else { unsafe { vehicle_of(me) } };
        // SAFETY: as above.
        let jason = unsafe { natives::call(N::GetPlayerCharacterHash, &[player_index()]) }[0] as u32 == super::JASON;
        // SAFETY: as above.
        if unsafe { super::garage::step(job, block, vehicle, jason) } != super::garage::Outcome::Waiting {
            self.set_garage(None);
        }
    }

    /// The options held on, applied again now and then (scripts set them too)
    /// and put back once when they are turned off.
    ///
    /// # Safety
    /// As [`Game::tick`].
    unsafe fn hold(&mut self, wants: &Wants, me: Ent, vehicle: Option<Ent>) {
        let a = &mut self.applied;
        let again = |held: bool, wanted: bool| (wanted && (!held || frame_mod(30))) || (held && !wanted);
        // SAFETY: (all calls below) as this function's.
        unsafe {
            if again(a.god, wants.god) {
                on(N::SetEntityInvincible, me, &[b(wants.god)]);
                a.god = wants.god;
            }
            if wants.never_wanted {
                if !a.never_wanted {
                    let max = natives::call(N::GetMaxWantedLevel, &[])[0] as u32 as i32;
                    a.max_wanted = (1..=6).contains(&max).then_some(max);
                }
                natives::call(N::SetMaxWantedLevel, &[0]);
                on(N::ClearPlayerWantedLevel, me, &[]);
                a.never_wanted = true;
            } else if a.never_wanted {
                natives::call(N::SetMaxWantedLevel, &[a.max_wanted.unwrap_or(5) as u64]);
                a.never_wanted = false;
            }
            if again(a.police_ignore, wants.police_ignore) {
                on(N::SetPoliceIgnorePlayer, me, &[b(wants.police_ignore)]);
                a.police_ignore = wants.police_ignore;
            }
            if again(a.everyone_ignore, wants.everyone_ignore) {
                on(N::SetEveryoneIgnorePlayer, me, &[b(wants.everyone_ignore)]);
                a.everyone_ignore = wants.everyone_ignore;
            }
            if again(a.no_ragdoll, wants.no_ragdoll) {
                on(N::SetPedCanRagdoll, me, &[b(!wants.no_ragdoll)]);
                a.no_ragdoll = wants.no_ragdoll;
            }
            if again(a.infinite_clip, wants.infinite_clip) {
                on(N::SetPedInfiniteAmmoClip, me, &[b(wants.infinite_clip)]);
                a.infinite_clip = wants.infinite_clip;
            }
            if again(a.seatbelt, wants.seatbelt) {
                on(N::SetPedCanBeKnockedOffVehicle, me, &[if wants.seatbelt { 1 } else { 0 }]);
                a.seatbelt = wants.seatbelt;
            }
            if again(a.invisible, wants.invisible) {
                on(N::SetEntityVisible, me, &[b(!wants.invisible)]);
                a.invisible = wants.invisible;
            }
            if again(a.freeze_time, wants.freeze_time) {
                natives::call(N::PauseClock, &[b(wants.freeze_time), 0]);
                a.freeze_time = wants.freeze_time;
            }
            let scale = if wants.time_scale > 0.0 { wants.time_scale } else { 1.0 };
            if (scale != 1.0 || a.time_scale.is_some()) && a.time_scale != Some(scale) {
                natives::call(N::SetTimeScale, &[f(scale)]);
                a.time_scale = (scale != 1.0).then_some(scale);
            }
            if wants.traffic < 1.0 {
                natives::call(N::SetVehicleDensityThisFrame, &[f(wants.traffic)]);
                natives::call(N::SetRandomVehicleDensityThisFrame, &[f(wants.traffic)]);
                natives::call(N::SetParkedVehicleDensityThisFrame, &[f(wants.traffic)]);
            }
            if wants.peds < 1.0 {
                natives::call(N::SetAmbientPedDensityThisFrame, &[f(wants.peds)]);
                natives::call(N::SetScenarioPedDensityThisFrame, &[f(wants.peds)]);
            }
            // The vehicle's: on the one the player is in; put back on one left.
            let target = if wants.vehicle_god { vehicle } else { None };
            if a.vehicle_god != target {
                if let Some(old) = a.vehicle_god.filter(|&v| exists(v)) {
                    vehicle_god(old, false);
                }
                if let Some(new) = target {
                    vehicle_god(new, true);
                }
                a.vehicle_god = target;
            } else if let Some(v) = target.filter(|_| frame_mod(30)) {
                vehicle_god(v, true);
            }
        }
    }

    /// Runs one thing the menu asked for.
    ///
    /// # Safety
    /// As [`Game::tick`].
    unsafe fn run(&mut self, command: Command, wants: &Wants, me: Ent, vehicle: Option<Ent>, jason: bool, frame: u32) {
        let need_vehicle = || {
            if vehicle.is_none() {
                super::status("Get in a vehicle first");
            }
            vehicle
        };
        // SAFETY: (all calls below) as this function's.
        unsafe {
            match command {
                Command::Heal => {
                    let max = on(N::GetEntityMaxHealth, me, &[0])[0] as u32;
                    if max > 0 {
                        on(N::SetEntityHealth, me, &[max as u64, 0, 0, 0, 0]);
                    }
                    super::status("Healed");
                }
                Command::ClearWanted => {
                    on(N::ClearPlayerWantedLevel, me, &[]);
                    super::status("Wanted level cleared");
                }
                Command::Spawn { model, preset } => self.spawn(model, preset, wants, me, frame),
                Command::Repair => {
                    if let Some(v) = need_vehicle() {
                        on(N::SetVehicleFixed, v, &[]);
                        on(N::SetVehicleEngineHealth, v, &[f(1000.0)]);
                        on(N::SetVehicleBodyHealth, v, &[f(1000.0)]);
                        on(N::SetVehiclePetrolTankHealth, v, &[f(1000.0)]);
                        on(N::SetVehicleDirtLevel, v, &[f(0.0)]);
                        super::status("Repaired");
                    }
                }
                Command::Clean => {
                    if let Some(v) = need_vehicle() {
                        on(N::SetVehicleDirtLevel, v, &[f(0.0)]);
                        super::status("Cleaned");
                    }
                }
                Command::Flip => {
                    if let Some(v) = need_vehicle() {
                        on(N::SetVehicleOnGroundProperly, v, &[0, 0, 0]);
                        super::status("Put back on its wheels");
                    }
                }
                Command::Boost => {
                    if let Some(v) = need_vehicle() {
                        let speed = ret_f32(on(N::GetEntitySpeed, v, &[])[0]);
                        on(N::SetVehicleForwardSpeed, v, &[f(speed.max(0.0) + 15.0), 0]);
                    }
                }
                Command::Stop => {
                    if let Some(v) = need_vehicle() {
                        on(N::SetVehicleForwardSpeed, v, &[f(0.0), 0]);
                    }
                }
                Command::Lock(locked) => {
                    if let Some(v) = need_vehicle() {
                        on(N::SetVehicleDoorsLocked, v, &[if locked { 2 } else { 1 }]);
                        super::status(if locked { "Doors locked" } else { "Doors unlocked" });
                    }
                }
                Command::KeepIt => {
                    if let Some(v) = need_vehicle() {
                        on(N::SetVehicleHasBeenOwnedByPlayer, v, &[1]);
                        on(N::SetVehicleIsStolen, v, &[0]);
                        super::status("Marked as yours, not stolen");
                    }
                }
                Command::DeleteVehicle => {
                    if let Some(v) = need_vehicle() {
                        delete(v);
                        if self.last_spawned == Some(v) {
                            self.last_spawned = None;
                        }
                        super::status("Vehicle deleted");
                    }
                }
                Command::SetHour(hour) => {
                    natives::call(N::SetClockTime, &[hour as u64 % 24, 0, 0, 1]);
                }
                Command::SetWeather(hash) => {
                    natives::call(N::SetWeatherType, &[hash as u64, 1, 1, 0, f(0.0), 0, 0]);
                }
                Command::ClearWeather => {
                    natives::call(N::ClearWeatherTypePersist, &[]);
                    natives::call(N::ClearOverrideWeather, &[]);
                    super::status("Weather back to the game's");
                }
                Command::ToWaypoint => self.go_to_waypoint(me, vehicle, frame),
                Command::SavePlace => {
                    let at = coords(me);
                    let heading = ret_f32(on(N::GetEntityHeading, me, &[])[0]);
                    self.saved.push(Place { at, heading });
                    if self.saved.len() > super::SAVED_PLACES {
                        self.saved.remove(0);
                    }
                    super::saved_places(self.saved.iter().map(|p| p.at).collect());
                    super::status("Position saved");
                }
                Command::GoToPlace(i) => {
                    if let Some(p) = self.saved.get(i).copied() {
                        let who = vehicle.unwrap_or(me);
                        put(who, p.at);
                        on(N::SetEntityHeading, who, &[f(p.heading)]);
                        super::status("Teleported");
                    }
                }
                Command::GarageSwap => {
                    if self.garage.is_none() {
                        self.set_garage(super::garage::start(vehicle, jason));
                    }
                }
            }
        }
    }

    /// The player into a new vehicle of `model` (the preview, if it is that one).
    ///
    /// # Safety
    /// As [`Game::tick`].
    unsafe fn spawn(&mut self, model: usize, preset: Option<u32>, wants: &Wants, me: Ent, frame: u32) {
        let label = models::MODELS[model].label;
        // SAFETY: (all calls below) as this function's.
        unsafe {
            if wants.replace_last
                && let Some(old) = self.last_spawned.take()
                && exists(old)
                && vehicle_of(me) != Some(old)
            {
                delete(old);
            }
            if let Some(p) = self.preview.filter(|p| p.model == model && p.preset == preset && exists(p.entity)) {
                // The preview becomes the vehicle: it is where the menu showed it.
                self.preview = None;
                self.spent = Some((model, preset));
                release_preview(p.entity);
                ready(p.entity, wants, me, wants.spawn_inside);
                self.last_spawned = Some(p.entity);
                self.grounding = Some((p.entity, frame, 0));
                super::status(&format!("{label} is yours"));
                return;
            }
            let mut place = ahead(me, 5.0, 0.0);
            // Made on the ground there, not at the player's height.
            if let Some(g) = ground_near(place.at[0], place.at[1], place.at[2]) {
                place.at[2] = g + 1.0;
            }
            self.asked = Some(Asked {
                purpose: Purpose::Drive { model, preset, inside: wants.spawn_inside },
                place,
                since: frame,
            });
            self.spent = Some((model, preset));
            super::status(&format!("Making {label}..."));
        }
    }

    /// Starts the vehicle waiting, if the script running imports the task's type.
    ///
    /// # Safety
    /// As [`Game::tick`].
    unsafe fn start_creation(&mut self, frame: u32, block: usize) {
        if self.running.is_some() {
            return;
        }
        let Some(asked) = self.asked else { return };
        // SAFETY: as this function's.
        let Some(token) = (unsafe { task_token(block, VEHICLE_TASK) }) else {
            if frame.wrapping_sub(asked.since) > 600 {
                self.asked = None;
                super::status("No script can make vehicles right now");
            }
            return;
        };
        self.asked = None;
        let model = match asked.purpose {
            Purpose::Preview { model } | Purpose::Drive { model, .. } => model,
        };
        let p = asked.place;
        let pos = vec3(p.at[0], p.at[1], p.at[2]);
        let cells = [
            models::MODELS[model].key,
            0,
            0,
            0xFFFF_FFFF_0000_0000,
            pos[0],
            pos[1],
            f(p.heading),
            0x1_0100,
            0,
            0,
            0xBF80_0000_0000_0000,
            0,
            0,
            token,
        ];
        // SAFETY: (all calls below) as this function's.
        let task = unsafe { natives::call(N::CreateVehicleAsync, &cells) }[0] as usize;
        if !plausible(task) {
            tracing::warn!(model = models::MODELS[model].name, "story menu: the title made no creation task");
            super::status("The game refused to make it");
            return;
        }
        let mut holder = [0u64; 4];
        // SAFETY: the title's pin, as vicehook calls it.
        let pin: unsafe extern "C" fn(*mut [u64; 4], usize) = unsafe { std::mem::transmute(base() + PIN) };
        unsafe { pin(&mut holder, task) };
        if holder[0] as u32 == 0 {
            tracing::warn!(model = models::MODELS[model].name, "story menu: no strong handle on the creation");
            super::status("The game refused to make it");
            return;
        }
        self.running = Some(Running { purpose: asked.purpose, holder, since: frame });
    }

    /// Takes the vehicle of a creation that is done.
    ///
    /// # Safety
    /// As [`Game::tick`].
    unsafe fn finish_creation(&mut self, frame: u32, block: usize, wants: &Wants, me: Ent) {
        let Some(running) = self.running.as_ref() else { return };
        // SAFETY: (all calls below) as this function's.
        let Some(task) = (unsafe { task_of(block, running.holder[0] as u32) }) else {
            tracing::warn!("story menu: the creation's handle reads nothing");
            self.running = None;
            return;
        };
        let state = unsafe { read::<u8>(task + TASK_STATE) }.unwrap_or(0);
        if state != TASK_DONE {
            if frame.wrapping_sub(running.since) > TASK_FRAMES {
                // Released before it is done the handle corrupts the heap: kept.
                tracing::warn!(state, "story menu: a creation did not finish; its handle is kept");
                self.running = None;
                super::status("The game did not make it in time");
            }
            return;
        }
        let error = unsafe { read::<u64>(task + TASK_ERROR) }.unwrap_or(1);
        let entity = Ent([
            unsafe { read::<u64>(task + TASK_ENTITY) }.unwrap_or(0),
            unsafe { read::<u64>(task + TASK_ENTITY + 8) }.unwrap_or(0),
        ]);
        let mut running = self.running.take().expect("checked above");
        // SAFETY: the title's release of the handle, the task being done.
        let unpin: unsafe extern "C" fn(*mut [u64; 4], usize) = unsafe { std::mem::transmute(base() + UNPIN) };
        unsafe { unpin(&mut running.holder, 0) };
        if error != 0 || entity.is_null() || unsafe { !exists(entity) } {
            tracing::warn!(error, "story menu: the title refused the vehicle");
            super::status("The game refused to make it");
            return;
        }
        unsafe {
            match running.purpose {
                Purpose::Preview { model } => {
                    let still = self.wanted.map(|(w, _)| w.0) == Some(model) && wants.preview.is_some();
                    if !still || self.preview.is_some() {
                        delete(entity);
                        return;
                    }
                    on(N::SetVehicleOnGroundProperly, entity, &[0, 0, 0]);
                    let lift = lift_of(entity);
                    on(N::FreezeEntityPosition, entity, &[1]);
                    // No collision until it is spawned: nothing bumps into it, it into nothing.
                    on(N::SetEntityCollision, entity, &[0, 0, 0]);
                    on(N::SetEntityInvincible, entity, &[1]);
                    on(N::SetVehicleDoorsLocked, entity, &[2]);
                    let heading = ret_f32(on(N::GetEntityHeading, entity, &[])[0]);
                    let mut preview = Preview { model, entity, preset: None, heading, lift };
                    hold_in_front(me, &preview);
                    self.learn_presets(model, entity);
                    if let Some(preset) = wants.preview.and_then(|(_, p)| p) {
                        on(N::ApplyVehiclePreset, entity, &[preset as u64]);
                        preview.preset = Some(preset);
                    }
                    self.preview = Some(preview);
                    super::status("");
                }
                Purpose::Drive { model, preset, inside } => {
                    self.learn_presets(model, entity);
                    if let Some(preset) = preset {
                        on(N::ApplyVehiclePreset, entity, &[preset as u64]);
                    }
                    ready(entity, wants, me, inside);
                    self.last_spawned = Some(entity);
                    self.grounding = Some((entity, frame, 0));
                    super::status(&format!("{} is yours", models::MODELS[model].label));
                }
            }
        }
    }

    /// The preview: made when the menu settles on a model, its preset as the
    /// menu points, turned a little each frame, taken away when not wanted.
    ///
    /// # Safety
    /// As [`Game::tick`].
    unsafe fn keep_preview(&mut self, frame: u32, wants: &Wants, me: Ent) {
        let want = wants.preview;
        if self.spent.is_some() && want != self.spent {
            self.spent = None;
        }
        let want = want.filter(|w| Some(*w) != self.spent);
        match self.wanted {
            Some((w, _)) if Some(w) == want => {}
            _ => self.wanted = want.map(|w| (w, frame)),
        }
        // SAFETY: (all calls below) as this function's.
        unsafe {
            if let Some(p) = self.preview {
                let keep = want.is_some_and(|(model, _)| model == p.model) && exists(p.entity);
                if !keep {
                    if exists(p.entity) {
                        delete(p.entity);
                    }
                    self.preview = None;
                } else {
                    let wanted_preset = want.and_then(|(_, preset)| preset);
                    if wanted_preset != p.preset {
                        match wanted_preset {
                            Some(preset) => {
                                on(N::ApplyVehiclePreset, p.entity, &[preset as u64]);
                                self.preview.as_mut().expect("checked").preset = Some(preset);
                            }
                            // No preset takes one off: the standard car is made again.
                            None => {
                                delete(p.entity);
                                self.preview = None;
                            }
                        }
                    }
                    if let Some(p) = self.preview.as_mut() {
                        p.heading = (p.heading + 1.2) % 360.0;
                        let p = *p;
                        // Held at the same distance in front of the camera each frame.
                        hold_in_front(me, &p);
                        on(N::SetEntityHeading, p.entity, &[f(p.heading)]);
                    }
                }
            }
            let Some(((model, _), since)) = self.wanted else { return };
            let busy = self.asked.is_some() || self.running.is_some();
            if self.preview.is_none() && !busy && frame.wrapping_sub(since) >= PREVIEW_SETTLE {
                let at = preview_spot(me, model, PREVIEW_LIFT);
                let place = Place { at, heading: (camera_yaw(me) + 180.0).rem_euclid(360.0) };
                self.asked = Some(Asked { purpose: Purpose::Preview { model }, place, since: frame });
            }
        }
    }

    /// Reads the presets of `model` from a vehicle of it, once.
    ///
    /// # Safety
    /// As [`Game::tick`].
    unsafe fn learn_presets(&mut self, model: usize, entity: Ent) {
        let key = models::MODELS[model].key;
        if self.presets.contains_key(&key) {
            return;
        }
        // SAFETY: as this function's.
        let list = unsafe { presets_of(entity) }.unwrap_or_default();
        tracing::info!(model = models::MODELS[model].name, presets = ?list.iter().map(|h| format!("{h:#010x}")).collect::<Vec<_>>(), "story menu: variants");
        self.presets.insert(key, list.clone());
        super::presets(model, list);
    }

    /// Teleports to the map's waypoint: held in the air until the ground
    /// under it is loaded, then put on it.
    ///
    /// # Safety
    /// As [`Game::tick`].
    unsafe fn go_to_waypoint(&mut self, me: Ent, vehicle: Option<Ent>, frame: u32) {
        // SAFETY: (all calls below) as this function's.
        unsafe {
            if !natives::has(N::GetWaypointCoords) || natives::call(N::IsWaypointActive, &[])[0] as u32 == 0 {
                super::status("Set a waypoint on the map first");
                return;
            }
            let [x, y, z] = ret_vec3(natives::call(N::GetWaypointCoords, &[]));
            tracing::info!(x, y, z, "story menu: waypoint");
            if !x.is_finite() || !y.is_finite() || x.abs() > 50_000.0 || y.abs() > 50_000.0 {
                super::status("The waypoint could not be read");
                return;
            }
            let who = vehicle.unwrap_or(me);
            let back = coords(who);
            put(who, [x, y, 600.0]);
            on(N::FreezeEntityPosition, who, &[1]);
            self.landing = Some(Landing { entity: who, x, y, fallback_z: z, back, since: frame });
            super::status("Teleporting...");
        }
    }

    /// Checks a vehicle just spawned again, once the physics had it, for
    /// having sunk under the ground.
    ///
    /// # Safety
    /// As [`Game::tick`].
    unsafe fn check_grounding(&mut self, frame: u32) {
        let Some((v, since, next)) = self.grounding else { return };
        // SAFETY: (all calls below) as this function's.
        unsafe {
            if next >= GROUND_CHECKS.len() || !exists(v) {
                self.grounding = None;
                return;
            }
            if frame.wrapping_sub(since) >= GROUND_CHECKS[next] {
                lift_above_ground(v);
                self.grounding = Some((v, since, next + 1));
            }
        }
    }

    /// Puts a teleport on the ground once it is there.
    ///
    /// # Safety
    /// As [`Game::tick`].
    unsafe fn land(&mut self, frame: u32) {
        let Some(l) = self.landing else { return };
        let waited = frame.wrapping_sub(l.since);
        // SAFETY: (all calls below) as this function's.
        unsafe {
            if !exists(l.entity) {
                self.landing = None;
                return;
            }
            let mut ground = [0f32; 16];
            let mut normal = [0f32; 16];
            let probe_z = [1000.0f32, 600.0, 300.0, 150.0][(waited / 15 % 4) as usize];
            let probe = vec3(l.x, l.y, probe_z);
            let found = waited >= 4
                && natives::call(
                    N::GetGroundZAndNormal,
                    &[probe[0], probe[1], ground.as_mut_ptr() as u64, normal.as_mut_ptr() as u64],
                )[0] as u32
                    != 0;
            if found && ground[0].is_finite() && ground[0] > -500.0 {
                put(l.entity, [l.x, l.y, ground[0] + 1.0]);
                on(N::FreezeEntityPosition, l.entity, &[0]);
                self.landing = None;
                super::status("Teleported");
            } else if waited > 300 {
                // No ground found: the waypoint's own height if it has one, else back.
                if l.fallback_z.abs() > 1.0 && l.fallback_z.is_finite() {
                    put(l.entity, [l.x, l.y, l.fallback_z + 1.0]);
                    super::status("Teleported (ground not found)");
                } else {
                    put(l.entity, l.back);
                    super::status("The ground there did not load");
                }
                on(N::FreezeEntityPosition, l.entity, &[0]);
                self.landing = None;
            }
        }
    }
}

/// Whether this frame is one of every `n`.
fn frame_mod(n: u32) -> bool {
    // SAFETY: the counter is a global of the image.
    let frame = unsafe { ((base() + FRAME_COUNT) as *const u32).read_volatile() };
    frame % n == 0
}

/// The player's ped (through the command as it was: no visit).
///
/// # Safety
/// As [`natives::call`].
pub(super) unsafe fn player_ped() -> Ent {
    // SAFETY: the command's handler as it was.
    let r = unsafe { natives::call_at(PLAYER_PED_ORIGINAL.load(Ordering::Relaxed), &[]) };
    Ent([r[0], r[1]])
}

/// The player's index.
///
/// # Safety
/// As [`natives::call`].
pub(super) unsafe fn player_index_cell() -> u64 {
    // SAFETY: forwarded.
    (unsafe { natives::call(N::GetPlayerIndex, &[]) })[0] as u32 as u64
}

fn player_index() -> u64 {
    // SAFETY: only called inside a tick.
    unsafe { player_index_cell() }
}

/// Whether `e` exists.
///
/// # Safety
/// As [`natives::call`].
pub(super) unsafe fn exists(e: Ent) -> bool {
    // SAFETY: forwarded.
    !e.is_null() && unsafe { on(N::DoesEntityExist, e, &[]) }[0] as u32 != 0
}

/// The vehicle the ped is in, if any.
///
/// # Safety
/// As [`natives::call`].
pub(super) unsafe fn vehicle_of(ped: Ent) -> Option<Ent> {
    // SAFETY: (all calls below) forwarded.
    unsafe {
        if on(N::IsPedInAnyVehicle, ped, &[0, 0, 0])[0] as u32 == 0 {
            return None;
        }
        let r = on(N::GetVehiclePedIsUsing, ped, &[0]);
        let v = Ent([r[0], r[1]]);
        exists(v).then_some(v)
    }
}

/// An entity's position.
///
/// # Safety
/// As [`natives::call`].
unsafe fn coords(e: Ent) -> [f32; 3] {
    // SAFETY: forwarded.
    ret_vec3(unsafe { on(N::GetEntityCoords, e, &[0]) })
}

/// Moves an entity to `at`.
///
/// # Safety
/// As [`natives::call`].
unsafe fn put(e: Ent, at: [f32; 3]) {
    let v = vec3(at[0], at[1], at[2]);
    // SAFETY: forwarded.
    unsafe { on(N::SetEntityCoords, e, &[v[0], v[1], 0, 0, 0, 0, f(0.0)]) };
}

/// A place `distance` ahead of the player along the camera, facing the
/// camera's way turned by `turn` degrees.
///
/// # Safety
/// As [`natives::call`].
unsafe fn ahead(me: Ent, distance: f32, turn: f32) -> Place {
    // SAFETY: (all calls below) forwarded.
    unsafe {
        let at = coords(me);
        let yaw = camera_yaw(me);
        let (x, y) = along(at, yaw, distance);
        Place { at: [x, y, at[2]], heading: (yaw + turn).rem_euclid(360.0) }
    }
}

/// `distance` from `at` along `yaw` (heading 0 faces north, +y, turning
/// left as it grows).
fn along(at: [f32; 3], yaw: f32, distance: f32) -> (f32, f32) {
    let rad = yaw.to_radians();
    (at[0] - rad.sin() * distance, at[1] + rad.cos() * distance)
}

/// The way the gameplay camera faces (the player's heading without it).
///
/// # Safety
/// As [`natives::call`].
unsafe fn camera_yaw(me: Ent) -> f32 {
    // SAFETY: (all calls below) forwarded.
    let yaw = unsafe {
        if natives::has(N::GetGameplayCamRot) {
            ret_vec3(natives::call(N::GetGameplayCamRot, &[2]))[2]
        } else {
            ret_f32(on(N::GetEntityHeading, me, &[])[0])
        }
    };
    if yaw.is_finite() { yaw } else { 0.0 }
}

/// Where the gameplay camera is (the player's position without it).
///
/// # Safety
/// As [`natives::call`].
unsafe fn camera_at(me: Ent) -> [f32; 3] {
    // SAFETY: (all calls below) forwarded.
    unsafe {
        let mine = coords(me);
        if !natives::has(N::GetGameplayCamCoord) {
            return mine;
        }
        let cam = ret_vec3(natives::call(N::GetGameplayCamCoord, &[]));
        // A camera far from the player (a cutscene's, or none yet) is not followed.
        let near = cam.iter().all(|c| c.is_finite())
            && (cam[0] - mine[0]).hypot(cam[1] - mine[1]) < 30.0
            && (cam[2] - mine[2]).abs() < 30.0;
        if near { cam } else { mine }
    }
}

/// The ground's height under (x, y), probed downward from `from`.
///
/// # Safety
/// As [`natives::call`].
unsafe fn ground_z(x: f32, y: f32, from: f32) -> Option<f32> {
    if !natives::has(N::GetGroundZAndNormal) {
        return None;
    }
    let mut ground = [0f32; 16];
    let mut normal = [0f32; 16];
    let probe = vec3(x, y, from);
    // SAFETY: forwarded; the command writes a float to each buffer.
    let found = unsafe {
        natives::call(N::GetGroundZAndNormal, &[probe[0], probe[1], ground.as_mut_ptr() as u64, normal.as_mut_ptr() as u64])
    }[0] as u32
        != 0;
    (found && ground[0].is_finite() && ground[0] > -500.0 && ground[0] <= from).then_some(ground[0])
}

/// The ground under (x, y) near height `z`: probed from a little above it
/// first (so a road under a bridge is not taken for the bridge), then from
/// higher up.
///
/// # Safety
/// As [`natives::call`].
unsafe fn ground_near(x: f32, y: f32, z: f32) -> Option<f32> {
    for lift in [3.0, 25.0, 150.0] {
        // SAFETY: forwarded.
        if let Some(g) = unsafe { ground_z(x, y, z + lift) } {
            return Some(g);
        }
    }
    None
}

/// How high a vehicle's origin stands above the ground: read once it was put
/// on its wheels, kept within reason.
///
/// # Safety
/// As [`natives::call`].
unsafe fn lift_of(v: Ent) -> f32 {
    // SAFETY: (all calls below) forwarded.
    unsafe {
        let at = coords(v);
        match ground_near(at[0], at[1], at[2]) {
            Some(g) if (0.05..4.0).contains(&(at[2] - g)) => at[2] - g,
            _ => PREVIEW_LIFT,
        }
    }
}

/// Where the preview of `model` stands: a fixed distance in front of the
/// camera, on the ground there (boats at the player's height: the ground
/// under water is the bottom).
///
/// # Safety
/// As [`natives::call`].
unsafe fn preview_spot(me: Ent, model: usize, lift: f32) -> [f32; 3] {
    // SAFETY: (all calls below) forwarded.
    unsafe {
        let class = models::MODELS[model].class;
        let cam = camera_at(me);
        let mine = coords(me);
        let (x, y) = along(cam, camera_yaw(me), preview_distance(class) + CAMERA_BEHIND);
        let z = if class == "Boat" {
            mine[2]
        } else {
            match ground_near(x, y, mine[2]) {
                Some(g) if (g - mine[2]).abs() < 40.0 => g + lift,
                _ => mine[2] + lift,
            }
        };
        [x, y, z]
    }
}

/// The preview put at its spot in front of the camera.
///
/// # Safety
/// As [`natives::call`].
unsafe fn hold_in_front(me: Ent, p: &Preview) {
    // SAFETY: (all calls below) forwarded.
    unsafe {
        let at = preview_spot(me, p.model, p.lift);
        if natives::has(N::SetEntityCoordsNoOffset) {
            let v = vec3(at[0], at[1], at[2]);
            on(N::SetEntityCoordsNoOffset, p.entity, &[v[0], v[1], 0, 0, 0, f(0.0)]);
        } else {
            put(p.entity, at);
        }
    }
}

/// A vehicle found under the ground put back on it: true if it was moved.
///
/// # Safety
/// As [`natives::call`].
unsafe fn lift_above_ground(v: Ent) -> bool {
    // SAFETY: (all calls below) forwarded.
    unsafe {
        let at = coords(v);
        // Probed from just above the car first: ground found there, above its
        // origin, is ground it sank into (and a bridge overhead is not taken
        // for it). Nothing under it at all: it fell through, so from high up.
        let Some(g) = ground_z(at[0], at[1], at[2] + 2.5).or_else(|| ground_z(at[0], at[1], at[2] + 60.0)) else {
            return false;
        };
        if !under_ground(at[2], g) {
            return false;
        }
        tracing::info!(z = at[2], ground = g, "story menu: a spawned vehicle was under the ground; put back on it");
        put(v, [at[0], at[1], g + 1.0]);
        on(N::SetVehicleOnGroundProperly, v, &[0, 0, 0]);
        true
    }
}

/// Whether a vehicle whose origin is at `z` is under ground found at `ground`.
fn under_ground(z: f32, ground: f32) -> bool {
    z < ground - 0.25
}

/// The indestructible vehicle options on `v`.
///
/// # Safety
/// As [`natives::call`].
unsafe fn vehicle_god(v: Ent, on_: bool) {
    // SAFETY: (all calls below) forwarded.
    unsafe {
        on(N::SetEntityInvincible, v, &[b(on_)]);
        on(N::SetVehicleCanBeVisiblyDamaged, v, &[b(!on_)]);
        on(N::SetVehicleTyresCanBurst, v, &[b(!on_)]);
    }
}

/// Deletes a vehicle: made the calling script's first (the title deletes
/// only what the calling script owns).
///
/// # Safety
/// As [`natives::call`].
unsafe fn delete(v: Ent) {
    // SAFETY: (all calls below) forwarded; the command clears the reference it is given.
    unsafe {
        on(N::SetEntityAsMissionEntity, v, &[1, 1]);
        let mut reference = v.0;
        natives::call(N::DeleteVehicle, &[reference.as_mut_ptr() as u64]);
    }
}

/// The preview set free to be driven.
///
/// # Safety
/// As [`natives::call`].
unsafe fn release_preview(v: Ent) {
    // SAFETY: (all calls below) forwarded.
    unsafe {
        on(N::SetEntityCollision, v, &[1, 1, 0]);
        on(N::FreezeEntityPosition, v, &[0]);
        on(N::SetEntityInvincible, v, &[0]);
        on(N::SetVehicleDoorsLocked, v, &[1]);
    }
}

/// A new vehicle made ready: on its wheels, engine on, the player in the
/// driver's seat if `inside`, and left to the title like any car.
///
/// # Safety
/// As [`natives::call`].
unsafe fn ready(v: Ent, wants: &Wants, me: Ent, inside: bool) {
    // SAFETY: (all calls below) forwarded.
    unsafe {
        on(N::SetVehicleOnGroundProperly, v, &[0, 0, 0]);
        lift_above_ground(v);
        if wants.vehicle_god {
            vehicle_god(v, true);
        }
        if inside {
            on(N::SetPedIntoVehicle, me, &[v.0[0], v.0[1], (-1i64) as u64]);
            on(N::SetVehicleEngineOn, v, &[1, 1, 0]);
        }
        let mut reference = v.0;
        natives::call(N::SetEntityAsNoLongerNeeded, &[reference.as_mut_ptr() as u64]);
    }
}

/// The token of the task type `hash` in the program running: its index in
/// the program's type space (the imports' ranges), or `None` if the program
/// does not import it.
///
/// # Safety
/// `block` is the calling script thread's TLS block.
unsafe fn task_token(block: usize, hash: u64) -> Option<u64> {
    // SAFETY: (all reads and the call) the title's structures, read as vicehook reads them.
    unsafe {
        let ctx = read::<usize>(block + TLS_SCRIPT)?;
        let vtable = read::<usize>(ctx)?;
        let program_of = read::<usize>(vtable + 0x20)?;
        if !plausible(program_of) {
            return None;
        }
        let program_of: unsafe extern "C" fn(usize) -> usize = std::mem::transmute(program_of);
        let program = program_of(ctx);
        let count = read::<u32>(program + 0x144)?.min(64) as usize;
        let table = read::<usize>(program + 0x148)?;
        for i in 0..count {
            let entry = table + i * 24;
            let module = read::<usize>(entry)?;
            let first = read::<u32>(entry + 0x10)?;
            let end = read::<u32>(entry + 0x14)?;
            let Some(records) = read::<usize>(module + 0x30) else { continue };
            let own = read::<u32>(module + 0x2C).unwrap_or(0);
            let span = if end > first { end - first } else { end };
            for k in 0..span.min(own).min(4096) {
                if read::<u64>(records + k as usize * 136 + 0x10) == Some(hash) {
                    return Some((first + k) as u64);
                }
            }
        }
        None
    }
}

/// The task a strong handle holds, in this thread's handle table.
///
/// # Safety
/// `block` is the calling thread's TLS block, the one that pinned `handle`.
unsafe fn task_of(block: usize, handle: u32) -> Option<usize> {
    // SAFETY: (all reads) the title's handle table, read as vicehook reads it.
    unsafe {
        let table = read::<usize>(block + TLS_HANDLES)?;
        let slots = read::<usize>(table + 0x1610)?;
        let stride = read::<u32>(table + 0x161C)? as usize;
        let index = ((handle >> 4) & 0xFF_FFFF) as usize;
        let object = read::<usize>(slots + index * stride)? & 0x00FF_FFFF_FFFF_FFFF;
        plausible(object).then_some(object)
    }
}

/// The preset hashes of the model of vehicle `v`, as
/// `_GET_POSSIBLE_PRESETS_FOR_VEHICLE` finds them: the vehicle's model
/// component, its preset key, and that key's record in the registry.
///
/// # Safety
/// As [`natives::call`].
unsafe fn presets_of(v: Ent) -> Option<Vec<u32>> {
    let base = base();
    // SAFETY: the commands' lock, as they take it.
    let lock: unsafe extern "C" fn(usize) = unsafe { std::mem::transmute(base + LOCK) };
    let unlock: unsafe extern "C" fn(usize) = unsafe { std::mem::transmute(base + UNLOCK) };
    unsafe { lock(base + COMMAND_LOCK) };
    // SAFETY: as the commands call it, the lock held.
    let found = unsafe { presets_locked(base, v) };
    unsafe { unlock(base + COMMAND_LOCK) };
    found
}

/// # Safety
/// As [`presets_of`], the commands' lock held.
unsafe fn presets_locked(base: usize, v: Ent) -> Option<Vec<u32>> {
    // SAFETY: (all below) the title's function and structures, read as it reads them.
    unsafe {
        let vehicle_of: unsafe extern "C" fn(*const [u64; 2]) -> usize = std::mem::transmute(base + VEHICLE_OF);
        let reference = v.0;
        let vehicle = vehicle_of(&reference);
        let id = read::<u32>(vehicle + VEHICLE_ID)?;
        if id & 0x3E_0000 != 0x4_0000 {
            return None;
        }
        let stride = read::<u32>(base + COMP_STRIDE)?;
        let map = read::<usize>(base + COMP_MAP)?;
        let index = (id & 0x1_FFFF).wrapping_mul(stride).wrapping_add(0x1E) as usize;
        let slot = read::<u16>(map + index * 2)?;
        if slot == 0xFFFF {
            return None;
        }
        let table = read::<usize>(base + COMP_TABLE)?;
        let size = read::<u64>(table + 0x1E8)? as usize;
        let start = read::<usize>(table + 0x1E0)?;
        let component = start + slot as usize * size;
        let key = read::<u32>(component + PRESET_KEY)?;
        let registry = read::<usize>(base + MODEL_PRESETS)?;
        let heap = read::<usize>(base + DATA_HEAP)?;
        let count = read::<u32>(registry + 0x14)?.min(100_000) as usize;
        let offsets = read::<usize>(registry + 0x18)?;
        if key == 0 {
            return Some(Vec::new());
        }
        for i in 0..count {
            let offset = read::<u32>(offsets + i * 4)?;
            if offset == 0 {
                continue;
            }
            let record = heap + offset as usize;
            if read::<u32>(record + 0x20)? != key {
                continue;
            }
            if read::<u8>(record + 0x19)? != 1 {
                return Some(Vec::new());
            }
            let n = read::<u32>(record + 0x2C)?.min(256) as usize;
            let list = read::<usize>(record + 0x30)?;
            let mut presets = Vec::with_capacity(n);
            for j in 0..n {
                let preset = read::<usize>(list + j * 8)?;
                let hash = read::<u32>(preset + 0x20)?;
                if super::DUMP_PRESETS.load(Ordering::Relaxed) {
                    let raw: Vec<u8> = (0..0x60).filter_map(|o| read::<u8>(preset + o)).collect();
                    tracing::info!(key = format_args!("{key:#010x}"), hash = format_args!("{hash:#010x}"), raw = ?raw, "story menu: preset record");
                }
                presets.push(hash);
            }
            return Some(presets);
        }
        Some(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::{along, under_ground};

    #[test]
    fn a_place_along_the_camera_is_that_far_its_way() {
        let (x, y) = along([10.0, 20.0, 5.0], 0.0, 8.0);
        assert!((x - 10.0).abs() < 1e-4 && (y - 28.0).abs() < 1e-4, "heading 0 is north");
        let (x, y) = along([0.0, 0.0, 0.0], 90.0, 8.0);
        assert!((x + 8.0).abs() < 1e-4 && y.abs() < 1e-4, "90 turns left, to the west");
        let (x, y) = along([3.0, 4.0, 0.0], 217.0, 11.0);
        assert!(((x - 3.0).hypot(y - 4.0) - 11.0).abs() < 1e-3, "the same distance any way");
    }

    #[test]
    fn only_a_vehicle_below_the_ground_is_lifted() {
        assert!(!under_ground(10.6, 10.0), "on its wheels");
        assert!(!under_ground(9.9, 10.0), "a low car, within reason");
        assert!(under_ground(9.0, 10.0));
        assert!(under_ground(-40.0, 10.0), "fallen through");
    }
}
