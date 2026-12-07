//! Jason's personal vehicle: the car the player is in made his, kept in his
//! garage. Ported from the ScriptHook VI trainer's "Replace Jason's personal
//! vehicle" (modpapi/scripthook-vi, `StepRegistration` and its helpers
//! `VI_GET_JASON_VEHICLE_SERVICE` and `VI_GET_JASON_VEHICLE_ITEM_SERIAL`,
//! GPL-3.0-or-later): it goes through the story's own vehicle service and
//! inventory scripts ([`super::script`]), so the game itself grants the car
//! and tracks it.
//!
//! The service belongs to the main story's script: every step runs on it
//! (the game side waits for that script to call in), at most five a second,
//! while the player stays in that car as Jason, for at most ten seconds:
//! 1. the service (from the story script's statics) and the car's serial
//!    (decorator);
//! 2. the serial of the vehicle equipped in Jason's inventory, and the one
//!    the service tracks as his personal vehicle;
//! 3. if the car is the equipped one: done if it is also the tracked one;
//!    else, a second after any grant, it is made the tracked one in place of
//!    the one before, and done once the service tracks it;
//! 4. otherwise the car is granted to Jason once (the story's grant, at its
//!    own price), and the steps go on until it is the equipped one.
//!
//! The car it replaces may leave Jason's garage; the player saves the game
//! to keep the change (the menu never saves).

use std::time::{Duration, Instant};

use super::game::{Ent, peek};
use super::natives::{self, N};
use super::script::{self, Failed};

/// The main story's script: the vehicle service is its.
pub(super) const MAIN_STORY: u32 = 0x5B5E_EFFE;
/// The story's programs: the vehicle service, the inventory, owned lists.
const SERVICE: u32 = 0x0E8E_47D1;
const INVENTORY: u32 = 0x08D1_7348;
const OWNED: u32 = 0xB6CB_0CEB;
/// The services object: a static of INVENTORY's (bytes in), an object of
/// type 0x41A of program 0xC3607FD5, holding Jason's vehicle service (of
/// type 0x4D1 of SERVICE) at 0x58; the service names its character at 0x124.
const SERVICES_STATIC: usize = 0x4868;
const SERVICES_PROGRAM: u32 = 0xC360_7FD5;
const SERVICES_TYPE: u32 = 0x41A;
const SERVICES_VEHICLE: usize = 0x58;
const SERVICE_TYPE: u32 = 0x4D1;
const SERVICE_CHARACTER: usize = 0x124;
/// An inventory item's details: an object of type 0x972 of program
/// 0x48391B87; its character at 0x10, serial at 0x14, flags at 0x24 (a
/// vehicle of the character's with the flag 0x800).
const DETAILS_PROGRAM: u32 = 0x4839_1B87;
const DETAILS_TYPE: u32 = 0x972;
const DETAILS_CHARACTER: usize = 0x10;
const DETAILS_SERIAL: usize = 0x14;
const DETAILS_FLAGS: usize = 0x24;
const DETAILS_VEHICLE: u32 = 0x800;
/// Functions (byte offsets) of those programs, with their cells.
/// SERVICE `[service, character, &inventory, 0]` -> ready.
const OPEN_INVENTORY: u32 = 0x0004_C5B7;
/// INVENTORY `[inventory]` -> the equipped item's GUID (two cells).
const EQUIPPED_GUID: u32 = 0x0006_E0BD;
/// INVENTORY `[inventory, guid, guid, &item]` -> valid.
const ITEM_OF_GUID: u32 = 0x0006_F19F;
/// INVENTORY `[item]` -> the item's details.
const ITEM_DETAILS: u32 = 0x0027_56B9;
/// INVENTORY `[inventory, &list]`: the owned vehicles.
const OWNED_LIST: u32 = 0x0061_2CD5;
/// OWNED `[list]` -> count; `[list, i]` -> a row of eight cells (GUID first).
const LIST_COUNT: u32 = 0x0008_1050;
const LIST_ROW: u32 = 0x0008_10A2;
/// SERVICE `[service, character]` -> the serial tracked as his personal vehicle.
const TRACKED: u32 = 0x0023_73F9;
/// SERVICE, nine cells: makes the equipped car the tracked one.
const FINALISE: u32 = 0x003A_1A82;
/// SERVICE, fourteen cells: grants the car (the last cell the story's price).
const GRANT: u32 = 0x003B_079C;
const GRANT_PRICE: u64 = 0x8DDD_3E99;
/// The decorator holding a vehicle's serial.
const SERIAL_DECOR: u64 = 0x45EE_BD7D;
/// A serial read as "none" besides 0.
const NO_SERIAL: u32 = u32::MAX;

const GIVE_UP: Duration = Duration::from_secs(10);
/// Past [`GIVE_UP`], when the game side gives a swap up that the story's
/// script stopped (or never started) stepping.
const OVERDUE: Duration = Duration::from_secs(12);
const RECHECK: Duration = Duration::from_millis(200);
const AFTER_GRANT: Duration = Duration::from_secs(1);
/// Rows of the owned list looked at.
const MOST_ROWS: u32 = 64;

/// A swap under way.
#[derive(Debug)]
pub(super) struct Job {
    vehicle: Ent,
    started: Instant,
    /// The car's serial as last read (0 or `NO_SERIAL`: none yet).
    serial: u32,
    /// The serial tracked before anything was sent.
    before: u32,
    /// Whether the grant or the finalising call was made.
    sent: bool,
    granted: Option<Instant>,
    finalised: bool,
    checked: Option<Instant>,
    /// Whether the story's script took a step.
    stepped: bool,
    /// Why the last step was not made, if it was not.
    failed: Option<Failed>,
    /// Why the service was last not found, if it was not.
    missing: Option<&'static str>,
}

/// What a step came to.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Waiting,
    Done,
    Failed,
}

/// Starts a swap for the car the player is in, if it can be made.
pub(super) fn start(vehicle: Option<Ent>, jason: bool) -> Option<Job> {
    if !super::GARAGE_READY.load(std::sync::atomic::Ordering::Relaxed) {
        super::status("The garage swap is not available in this build");
        return None;
    }
    let Some(vehicle) = vehicle else {
        super::status("Get in the car you want first");
        return None;
    };
    if !jason {
        super::status("Only Jason has a personal vehicle");
        return None;
    }
    tracing::info!("story menu: garage swap started");
    super::status("Checking Jason's garage...");
    Some(Job {
        vehicle,
        started: Instant::now(),
        serial: 0,
        before: 0,
        sent: false,
        granted: None,
        finalised: false,
        checked: None,
        stepped: false,
        failed: None,
        missing: None,
    })
}

/// Ends a job with `text` on the status line.
fn end(outcome: Outcome, text: &str) -> Outcome {
    tracing::info!(?outcome, text, "story menu: garage swap");
    super::status(text);
    outcome
}

/// Whether `job` is due a step (at most five a second).
pub(super) fn due(job: &Job) -> bool {
    job.checked.is_none_or(|t| t.elapsed() >= RECHECK)
}

/// Whether `job` is to be given up because the story's script stopped
/// stepping it (it gives up by itself while it steps); said on the status
/// line.
pub(super) fn overdue(job: &Job) -> bool {
    if job.started.elapsed() < OVERDUE {
        return false;
    }
    let text = if !job.stepped {
        "Jason's garage did not answer (the story script did not run); nothing changed"
    } else if job.sent {
        "The garage did not confirm the swap"
    } else {
        "Jason's garage is not available right now"
    };
    end(Outcome::Failed, text);
    true
}

/// One step of `job`.
///
/// # Safety
/// As [`super::script::call`]: inside a command call of the main story's
/// script running on this OS thread, `block` its TLS block.
pub(super) unsafe fn step(job: &mut Job, block: usize, vehicle: Option<Ent>, jason: bool) -> Outcome {
    job.stepped = true;
    job.checked = Some(Instant::now());
    if vehicle != Some(job.vehicle) {
        let text = if job.sent { "You left the car before the garage confirmed" } else { "You left the car: nothing changed" };
        return end(Outcome::Failed, text);
    }
    if !jason {
        return end(Outcome::Failed, "Only Jason has a personal vehicle");
    }
    if job.started.elapsed() > GIVE_UP {
        let text = if job.sent { "The garage did not confirm the swap" } else { "Jason's garage is not available right now" };
        return end(Outcome::Failed, text);
    }
    // SAFETY: (all calls below) the caller's contract.
    match unsafe { step_calls(job, block) } {
        Ok(outcome) => outcome,
        Err(Failed::Unfinished) => {
            super::GARAGE_READY.store(false, std::sync::atomic::Ordering::Relaxed);
            end(Outcome::Failed, "The garage script failed; the swap is off (see the log)")
        }
        // Not now: tried again until it gives up (said once a reason).
        Err(e) => {
            if job.failed != Some(e) {
                tracing::info!(?e, "story menu: garage step not made; tried again");
                job.failed = Some(e);
            }
            Outcome::Waiting
        }
    }
}

/// The equipped vehicle: its GUID and serial (0 if it has none).
#[derive(Debug, Clone, Copy, Default)]
struct Equipped {
    guid: [u64; 2],
    serial: u32,
}

/// # Safety
/// As [`step`].
unsafe fn step_calls(job: &mut Job, block: usize) -> Result<Outcome, Failed> {
    // SAFETY: (all calls below) as this function's.
    unsafe {
        let service = match service(block) {
            Ok(service) => service,
            Err(why) => {
                if job.missing != Some(why) {
                    tracing::info!(why, "story menu: Jason's vehicle service not found");
                    job.missing = Some(why);
                }
                if job.sent {
                    return Ok(Outcome::Waiting);
                }
                return Ok(end(Outcome::Failed, "Jason's garage is not available right now"));
            }
        };
        // Read again each step: the grant gives the car its serial.
        if super::game::exists(job.vehicle) {
            job.serial = serial_of(job.vehicle);
        }
        let Some(equipped) = equipped(block, service, job.serial)? else {
            return Ok(Outcome::Waiting);
        };
        let mut tracked = [0u64; 1];
        script::call(block, SERVICE, TRACKED, &[service, super::JASON as u64], &mut tracked)?;
        let tracked = tracked[0] as u32;
        if !job.sent {
            job.before = tracked;
        }
        let is_equipped = job.serial != 0 && job.serial != NO_SERIAL && job.serial == equipped.serial;
        if is_equipped {
            if tracked == equipped.serial {
                let text = if job.sent {
                    "Done: this is now Jason's personal vehicle. Save the game to keep it."
                } else {
                    "This is already Jason's personal vehicle"
                };
                return Ok(end(Outcome::Done, text));
            }
            if tracked != 0 && tracked != NO_SERIAL && tracked != job.before {
                return Ok(end(Outcome::Failed, "Another car became Jason's meanwhile; stopped"));
            }
            if job.finalised || job.granted.is_some_and(|t| t.elapsed() < AFTER_GRANT) {
                return Ok(Outcome::Waiting);
            }
            if serial_of(job.vehicle) != equipped.serial {
                return Ok(Outcome::Waiting);
            }
            let previous = if tracked == NO_SERIAL { 0 } else { tracked };
            let v = job.vehicle.0;
            let g = equipped.guid;
            let cells = [service, v[0], v[1], 1, equipped.serial as u64, g[0], g[1], previous as u64, (previous != 0) as u64];
            // A call not made (`Err` before it) is tried again; one made is not.
            script::call(block, SERVICE, FINALISE, &cells, &mut [])?;
            job.finalised = true;
            job.sent = true;
            tracing::info!(
                serial = format_args!("{:#x}", equipped.serial),
                previous = format_args!("{previous:#x}"),
                "story menu: made the car Jason's tracked vehicle"
            );
            super::status("Making it Jason's personal vehicle...");
            return Ok(Outcome::Waiting);
        }
        if job.sent {
            // Granted: waiting for it to be the equipped one.
            return Ok(Outcome::Waiting);
        }
        let v = job.vehicle.0;
        let cells = [service, v[0], v[1], 0, 0, 0, 1, 0, 1, 1, 0, 0, 0, GRANT_PRICE];
        script::call(block, SERVICE, GRANT, &cells, &mut [])?;
        job.sent = true;
        job.granted = Some(Instant::now());
        tracing::info!(
            tracked = format_args!("{tracked:#x}"),
            serial = format_args!("{:#x}", job.serial),
            "story menu: car granted to Jason"
        );
        super::status("Sent to Jason's garage...");
        Ok(Outcome::Waiting)
    }
}

/// Jason's vehicle service, as ScriptHook VI's `VI_GET_JASON_VEHICLE_SERVICE`
/// finds it on the main story's script: the services object in the statics
/// of its inventory program, the vehicle service in it, each checked to be
/// the script object it should be, and the service Jason's. Else why not.
///
/// # Safety
/// As [`step`].
unsafe fn service(block: usize) -> Result<u64, &'static str> {
    // SAFETY: (all below) the calling thread's block and running script.
    let thread = unsafe { script::running(block) }.ok_or("no script running")?;
    if unsafe { script::root_name(thread) } != Some(MAIN_STORY) {
        return Err("not the main story's script");
    }
    let cell = unsafe { script::static_address(thread, INVENTORY, SERVICES_STATIC) }.ok_or("no inventory statics")?;
    let services = peek::<usize>(cell).ok_or("services unreadable")?;
    if !script::is_object(services, SERVICES_PROGRAM, SERVICES_TYPE) {
        return Err("no services object");
    }
    let service = peek::<usize>(services + SERVICES_VEHICLE).ok_or("vehicle service unreadable")?;
    if !script::is_object(service, SERVICE, SERVICE_TYPE) {
        return Err("no vehicle service");
    }
    if peek::<u32>(service + SERVICE_CHARACTER) != Some(super::JASON) {
        return Err("the vehicle service is not Jason's");
    }
    Ok(service as u64)
}

/// The serial an inventory item's details hold, as ScriptHook VI's
/// `VI_GET_JASON_VEHICLE_ITEM_SERIAL` reads it: 0 unless they are the
/// details of a vehicle of Jason's.
fn details_serial(details: usize) -> u32 {
    if !script::is_object(details, DETAILS_PROGRAM, DETAILS_TYPE) {
        return 0;
    }
    let jasons = peek::<u32>(details + DETAILS_CHARACTER) == Some(super::JASON);
    let vehicle = peek::<u32>(details + DETAILS_FLAGS).is_some_and(|f| f & DETAILS_VEHICLE != 0);
    if jasons && vehicle { peek::<u32>(details + DETAILS_SERIAL).unwrap_or(0) } else { 0 }
}

/// A vehicle's serial (its decorator), 0 if it has none.
///
/// # Safety
/// As [`natives::call`].
unsafe fn serial_of(v: Ent) -> u32 {
    // SAFETY: forwarded.
    (unsafe { natives::call(N::DecorGetInt, &[v.0[0], v.0[1], SERIAL_DECOR]) })[0] as u32
}

/// The vehicle equipped in Jason's inventory, or `None` while the
/// inventory is not ready. When the equipped GUID leads to no serial (it can
/// point at a car demoted since), the owned list is searched for `wanted`.
///
/// # Safety
/// As [`step`].
unsafe fn equipped(block: usize, service: u64, wanted: u32) -> Result<Option<Equipped>, Failed> {
    // SAFETY: (all calls below) as this function's; the out cells live through each call.
    unsafe {
        let mut inventory = [0u64; 16];
        let mut ready = [0u64; 1];
        let args = [service, super::JASON as u64, inventory.as_mut_ptr() as u64, 0];
        script::call(block, SERVICE, OPEN_INVENTORY, &args, &mut ready)?;
        let inventory = inventory[0];
        if ready[0] as u32 == 0 || inventory == 0 {
            return Ok(None);
        }
        let mut guid = [0u64; 2];
        script::call(block, INVENTORY, EQUIPPED_GUID, &[inventory], &mut guid)?;
        let serial = item_serial(block, inventory, guid)?;
        if serial != 0 || wanted == 0 || wanted == NO_SERIAL {
            return Ok(Some(Equipped { guid, serial }));
        }
        let mut list = [0u64; 16];
        let mut returned = [0u64; 1];
        script::call(block, INVENTORY, OWNED_LIST, &[inventory, list.as_mut_ptr() as u64], &mut returned)?;
        let list = list[0];
        if list == 0 {
            return Ok(Some(Equipped { guid, serial: 0 }));
        }
        let mut count = [0u64; 1];
        script::call(block, OWNED, LIST_COUNT, &[list], &mut count)?;
        for i in 0..(count[0] as u32).min(MOST_ROWS) {
            let mut row = [0u64; 8];
            script::call(block, OWNED, LIST_ROW, &[list, i as u64], &mut row)?;
            let found = item_serial(block, inventory, [row[0], row[1]])?;
            if found != 0 && found == wanted {
                return Ok(Some(Equipped { guid: [row[0], row[1]], serial: found }));
            }
        }
        Ok(Some(Equipped { guid, serial: 0 }))
    }
}

/// The serial of the inventory item with `guid`, 0 if none.
///
/// # Safety
/// As [`step`].
unsafe fn item_serial(block: usize, inventory: u64, guid: [u64; 2]) -> Result<u32, Failed> {
    if guid == [0; 2] {
        return Ok(0);
    }
    // SAFETY: (all calls below) as this function's; the out cells live through the call.
    unsafe {
        let mut item = [0u64; 16];
        let mut valid = [0u64; 1];
        script::call(block, INVENTORY, ITEM_OF_GUID, &[inventory, guid[0], guid[1], item.as_mut_ptr() as u64], &mut valid)?;
        if valid[0] as u32 == 0 || item[0] == 0 {
            return Ok(0);
        }
        let mut details = [0u64; 1];
        script::call(block, INVENTORY, ITEM_DETAILS, &[item[0]], &mut details)?;
        Ok(details_serial(details[0] as usize))
    }
}

#[cfg(test)]
mod tests {
    use super::super::script::fake::*;
    use super::*;

    /// The main story's script with Jason's vehicle service in its
    /// inventory statics, as the title lays them out: the TLS block (its
    /// script field), and what keeps the rest alive.
    struct Story {
        block: Vec<u64>,
        service: Vec<u64>,
        _keep: (Vec<u64>, Vec<u64>, Vec<u64>, Program, Program, Program),
    }

    fn story(root_name: u32) -> Story {
        let root = Program::new(root_name, 0, &[(root_name, 0), (INVENTORY, 0x200)]);
        let services_program = Program::new(SERVICES_PROGRAM, SERVICES_TYPE + 1, &[]);
        let service_program = Program::new(SERVICE, SERVICE_TYPE + 1, &[]);
        let mut statics = block(0x200 + SERVICES_STATIC + 8);
        let mut services = block(0x60);
        let mut service = block(0x130);
        put(&mut service, 0, service_program.record(SERVICE_TYPE));
        put(&mut service, SERVICE_CHARACTER, super::super::JASON);
        put(&mut services, 0, services_program.record(SERVICES_TYPE));
        put(&mut services, SERVICES_VEHICLE, at(&service));
        put(&mut statics, 0x200 + SERVICES_STATIC, at(&services));
        let thread = thread(&root, &statics);
        let mut tls = block(super::super::game::TLS_SCRIPT + 8);
        put(&mut tls, super::super::game::TLS_SCRIPT, at(&thread));
        Story { block: tls, service, _keep: (thread, statics, services, root, services_program, service_program) }
    }

    #[test]
    fn jasons_vehicle_service_is_found_in_the_story_scripts_statics() {
        let s = story(MAIN_STORY);
        // SAFETY: (all below) the fake structures live through the test.
        assert_eq!(unsafe { service(at(&s.block)) }, Ok(at(&s.service) as u64));
        let mut s = story(MAIN_STORY);
        put(&mut s.service, SERVICE_CHARACTER, 0x1234_5678u32);
        assert!(unsafe { service(at(&s.block)) }.is_err(), "not Jason's");
        let s = story(0x1111_1111);
        assert!(unsafe { service(at(&s.block)) }.is_err(), "another script");
    }

    #[test]
    fn an_items_serial_is_read_only_from_jasons_vehicle_details() {
        let program = Program::new(DETAILS_PROGRAM, DETAILS_TYPE + 1, &[]);
        let mut details = block(0x30);
        put(&mut details, 0, program.record(DETAILS_TYPE));
        put(&mut details, DETAILS_CHARACTER, super::super::JASON);
        put(&mut details, DETAILS_SERIAL, 0x00C0_FFEEu32);
        put(&mut details, DETAILS_FLAGS, DETAILS_VEHICLE | 1);
        assert_eq!(details_serial(at(&details)), 0x00C0_FFEE);
        put(&mut details, DETAILS_FLAGS, 1u32);
        assert_eq!(details_serial(at(&details)), 0, "not a vehicle");
        put(&mut details, DETAILS_FLAGS, DETAILS_VEHICLE);
        put(&mut details, DETAILS_CHARACTER, 0x1234_5678u32);
        assert_eq!(details_serial(at(&details)), 0, "not Jason's");
        put(&mut details, DETAILS_CHARACTER, super::super::JASON);
        put(&mut details, 0, program.record(DETAILS_TYPE - 1));
        assert_eq!(details_serial(at(&details)), 0, "another type");
        assert_eq!(details_serial(0), 0);
    }
}
