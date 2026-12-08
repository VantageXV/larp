//! The script commands ("natives") of build 1.0.2.1 the story menu calls,
//! and the call itself.
//!
//! A command's handler takes one argument, a [`Context`]: the argument
//! cells, the return cells and the count of argument cells. Entities are
//! 16-byte references (two cells), a `Vector3` is two cells (`x | y << 32`,
//! `z`), a float or a `BOOL` is the low dword of a cell, a pointer one cell.
//! Each handler starts with `cmp dword [rcx+10h], 0; js cold`, and its cold
//! block loads the command's id with `mov r64, imm64`: [`resolve`] reads
//! that id at every address below before the address is used, so a command
//! whose code is not where the table says is left out, not called.
//!
//! Ids, addresses and cell counts: the ScriptHook VI native database
//! (modpapi/scripthook-vi, `nativedb/db/1794606036/natives.json`,
//! CC BY 4.0), each checked here against the image.

use std::sync::atomic::{AtomicUsize, Ordering};

/// What a handler is given (`rcx`).
#[repr(C)]
pub(super) struct Context {
    pub(super) args: *mut u64,
    pub(super) ret: *mut u64,
    /// The count of argument cells; negative asks the handler for its id.
    pub(super) argc: i32,
    pub(super) reserved: u32,
    /// Zeroed room past the fields the handlers read.
    pub(super) spare: [u64; 6],
}

#[repr(C, align(16))]
struct Cells([u64; 32]);

macro_rules! natives {
    ($($name:ident = $id:literal @ $rva:literal / $argc:literal;)*) => {
        /// A command the menu calls.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[allow(clippy::enum_variant_names)]
        pub(super) enum N { $($name),* }

        /// Each command's name (for the log), id, address (image offset)
        /// and count of argument cells, in the order of [`N`].
        const TABLE: &[(&str, u64, usize, u8)] = &[$((stringify!($name), $id, $rva, $argc)),*];
    };
}

natives! {
    PlayerPedId = 0x6471F11FF69D8A77 @ 0x0450_4480 / 0;
    GetPlayerIndex = 0x26A8372BB81C7A4F @ 0x0450_1320 / 0;
    GetPlayerCharacterHash = 0x6BB683FC651CCE47 @ 0x0450_0A90 / 1;
    DoesEntityExist = 0xD1F0E9882BD42914 @ 0x03C0_7510 / 2;
    SetEntityInvincible = 0x3BD903475A3C78C9 @ 0x03C1_4370 / 3;
    SetEntityHealth = 0x742054EA53D89812 @ 0x03C1_3BE0 / 7;
    GetEntityMaxHealth = 0x92E8F3C3EA28A89F @ 0x03C0_A3E0 / 3;
    GetEntityCoords = 0x6C660BB25792A0F9 @ 0x03C0_9D00 / 3;
    SetEntityCoords = 0xF9F5FD94F97BC258 @ 0x03C1_3760 / 9;
    SetEntityCoordsNoOffset = 0x53E25C7ADC65CCAE @ 0x03C1_36D0 / 8;
    SetEntityCollision = 0xF6BAC47309907DF6 @ 0x03C1_34D0 / 5;
    GetEntityHeading = 0x91D0AAF83DCF226A @ 0x03C0_9ED0 / 2;
    SetEntityHeading = 0xBA3B9AE430D463F9 @ 0x03C1_3B80 / 3;
    GetEntitySpeed = 0x5ACC207E04945AEF @ 0x03C0_A900 / 2;
    FreezeEntityPosition = 0x294E68AB82610485 @ 0x03C0_8A00 / 3;
    SetEntityVisible = 0x37B27ED0E86B4B03 @ 0x03C1_4F80 / 3;
    SetEntityAsMissionEntity = 0xF7D1A79123E63D77 @ 0x03C1_2F00 / 4;
    SetEntityAsNoLongerNeeded = 0xBE729DC69D64058B @ 0x03C1_3060 / 1;
    SetMaxWantedLevel = 0x11DC91E6D75B42D3 @ 0x03E9_0B70 / 1;
    GetMaxWantedLevel = 0x1D4867B52FB3052E @ 0x03E8_6760 / 0;
    ClearPlayerWantedLevel = 0x6D738559B1B46693 @ 0x03E8_3400 / 2;
    SetPoliceIgnorePlayer = 0x3CDC5451252F7504 @ 0x03E9_0FF0 / 3;
    SetEveryoneIgnorePlayer = 0x76DA47ADCB9CF589 @ 0x03E9_0490 / 3;
    SetPedCanRagdoll = 0xA95AB1D54ED7C88F @ 0x04BD_83B0 / 3;
    SetPedInfiniteAmmoClip = 0x494358BE0455E1F9 @ 0x04A9_0C30 / 3;
    SetPedCanBeKnockedOffVehicle = 0xE4B883B7859ACA96 @ 0x04BF_8DA0 / 3;
    GetVehiclePedIsUsing = 0xE5D157829F6B52FE @ 0x04BF_5050 / 3;
    IsPedInAnyVehicle = 0xE2DA35F466854298 @ 0x04BF_5E90 / 5;
    SetPedIntoVehicle = 0x61E3F9C208A4F29D @ 0x04BF_8EA0 / 5;
    SetClockTime = 0x04D21127C5AD3A60 @ 0x03CD_69A0 / 4;
    PauseClock = 0x6D40C881B2E5A6F3 @ 0x03CD_53C0 / 2;
    SetTimeScale = 0xAF7AB7A9697D509F @ 0x03E9_1720 / 1;
    SetWeatherType = 0x01F6A4A5A6E8B0E5 @ 0x03E9_20D0 / 7;
    ClearWeatherTypePersist = 0xECE1B51627A201A3 @ 0x03E8_3470 / 0;
    ClearOverrideWeather = 0x9001C33C7F5C670E @ 0x03E8_30B0 / 0;
    SetVehicleDensityThisFrame = 0x03D84ECC9F9C8B14 @ 0x04A9_2990 / 1;
    SetRandomVehicleDensityThisFrame = 0x6F1E15F3E06E2BBB @ 0x04A9_0FD0 / 1;
    SetParkedVehicleDensityThisFrame = 0xC729E2B501205689 @ 0x04A9_08C0 / 1;
    SetAmbientPedDensityThisFrame = 0x1DF591DA54F2AAC0 @ 0x04BD_BD40 / 1;
    SetScenarioPedDensityThisFrame = 0x5E3FC76785AA9EBC @ 0x04BD_B5E0 / 1;
    GetGameplayCamCoord = 0xF467A691A6ACDFDF @ 0x03CD_1E40 / 0;
    GetGameplayCamRot = 0xA7D6A859FDAD2D4A @ 0x03CD_1FC0 / 1;
    IsWaypointActive = 0x3954A11BDFD4E440 @ 0x044C_0DE0 / 0;
    GetWaypointCoords = 0x3C0878C4D64CF2F8 @ 0x044B_E440 / 0;
    GetGroundZAndNormal = 0x9CE61954D5D63565 @ 0x03E8_5910 / 4;
    SetVehicleFixed = 0x562E51A9867EED7D @ 0x04A9_3300 / 2;
    SetVehicleEngineHealth = 0x74B9AB107423A466 @ 0x04A9_3100 / 3;
    SetVehicleBodyHealth = 0x0D73985FAA33551B @ 0x04A9_1FD0 / 3;
    SetVehiclePetrolTankHealth = 0x1C4136B3954D6E71 @ 0x04A9_4170 / 3;
    SetVehicleDirtLevel = 0x116EA2F58A73CB9F @ 0x04A9_2AA0 / 3;
    SetVehicleCanBeVisiblyDamaged = 0x17EEABE3B407ECE5 @ 0x04A9_2270 / 3;
    SetVehicleTyresCanBurst = 0xCAEF901A142F5B16 @ 0x04A9_4D40 / 3;
    SetVehicleOnGroundProperly = 0xFE1F80AD8D9CCCDA @ 0x04A9_4020 / 5;
    SetVehicleForwardSpeed = 0x60ED09180606D50B @ 0x04A9_33C0 / 4;
    SetVehicleEngineOn = 0x3465D18749B305EB @ 0x04A9_3160 / 5;
    SetVehicleDoorsLocked = 0xF8A2AA2669087595 @ 0x04A9_2FE0 / 3;
    SetVehicleHasBeenOwnedByPlayer = 0x12C6863A44A5C057 @ 0x04A9_35A0 / 3;
    SetVehicleIsStolen = 0x200DA36593CD037E @ 0x04A9_3AF0 / 3;
    DeleteVehicle = 0x73B58F071DF56F62 @ 0x04A8_0530 / 1;
    CreateVehicleAsync = 0xE964952958DEF7B3 @ 0x04A8_0260 / 14;
    ApplyVehiclePreset = 0x6641A3E95C5A9BCF @ 0x04A7_E950 / 3;
    DecorGetInt = 0x889D0264BB249D8D @ 0x03CD_A430 / 3;
}

const COUNT: usize = TABLE.len();

/// Each command's handler (its address), 0 while unresolved or left out.
static HANDLERS: [AtomicUsize; COUNT] = [const { AtomicUsize::new(0) }; COUNT];

/// The id a handler's cold block loads, read from its code at `at`: the
/// `cmp dword [rcx+10h], 0` in its first 64 bytes, the `js` after it, and
/// the `mov r64, imm64` in the first 16 bytes of the block it jumps to.
///
/// # Safety
/// `at` is in the mapped image's code, with 96 bytes readable after it and
/// after the block a `js` there can reach.
pub(super) unsafe fn handler_id(at: usize) -> Option<u64> {
    // SAFETY: the caller's contract.
    let code = unsafe { std::slice::from_raw_parts(at as *const u8, 96) };
    let cmp = code[..64].windows(4).position(|w| w == [0x83, 0x79, 0x10, 0x00])?;
    let mut cold = None;
    for i in cmp + 4..(cmp + 20).min(code.len() - 6) {
        if code[i] == 0x78 {
            cold = Some(at as isize + i as isize + 2 + code[i + 1] as i8 as isize);
            break;
        }
        if code[i] == 0x0F && code[i + 1] == 0x88 {
            let rel = i32::from_le_bytes(code[i + 2..i + 6].try_into().ok()?);
            cold = Some(at as isize + i as isize + 6 + rel as isize);
            break;
        }
    }
    // SAFETY: the caller's contract: the cold block is mapped code too.
    let block = unsafe { std::slice::from_raw_parts(cold? as usize as *const u8, 26) };
    (0..16).find_map(|k| {
        ((block[k] == 0x48 || block[k] == 0x49) && (0xB8..=0xBF).contains(&block[k + 1]))
            .then(|| u64::from_le_bytes(block[k + 2..k + 10].try_into().expect("eight bytes")))
    })
}

/// Checks every command's handler in the image at `base` and keeps those
/// whose id matches. Returns the names of the ones left out.
///
/// # Safety
/// `base` is the mapped build 1.0.2.1 image.
pub(super) unsafe fn resolve(base: usize) -> Vec<&'static str> {
    let mut missing = Vec::new();
    for (i, &(name, id, rva, _)) in TABLE.iter().enumerate() {
        // SAFETY: the table's addresses are in the image's code (checked by build hash).
        match unsafe { handler_id(base + rva) } {
            Some(found) if found == id => HANDLERS[i].store(base + rva, Ordering::Relaxed),
            _ => missing.push(name),
        }
    }
    missing
}

/// Whether `n` was found in the image.
pub(super) fn has(n: N) -> bool {
    HANDLERS[n as usize].load(Ordering::Relaxed) != 0
}

/// The handler of `n` (0 if left out).
pub(super) fn address(n: N) -> usize {
    HANDLERS[n as usize].load(Ordering::Relaxed)
}

/// Calls `n` with `args` (its cell count, by the table) and returns its
/// first four return cells; nothing is called, and zeroes are returned, if
/// the command was left out.
///
/// # Safety
/// The calling thread runs a script (inside a command call of the title's),
/// and `args` are the cells `n` takes.
pub(super) unsafe fn call(n: N, args: &[u64]) -> [u64; 4] {
    let at = address(n);
    debug_assert_eq!(args.len(), TABLE[n as usize].3 as usize, "{}", TABLE[n as usize].0);
    if at == 0 {
        return [0; 4];
    }
    // SAFETY: forwarded.
    unsafe { call_at(at, args) }
}

/// Calls the handler at `at` with `args`.
///
/// # Safety
/// As [`call`]; `at` is a command handler taking `args`.
pub(super) unsafe fn call_at(at: usize, args: &[u64]) -> [u64; 4] {
    let mut cells = Cells([0; 32]);
    let n = args.len().min(cells.0.len());
    cells.0[..n].copy_from_slice(&args[..n]);
    let mut ret = Cells([0; 32]);
    let mut context = Context {
        args: cells.0.as_mut_ptr(),
        ret: ret.0.as_mut_ptr(),
        argc: n as i32,
        reserved: 0,
        spare: [0; 6],
    };
    // SAFETY: `at` is a handler of this signature (checked by `resolve`).
    let handler: unsafe extern "C" fn(*mut Context) = unsafe { std::mem::transmute(at) };
    // SAFETY: the caller's contract.
    unsafe { handler(&mut context) };
    [ret.0[0], ret.0[1], ret.0[2], ret.0[3]]
}

/// How many commands were found.
pub(super) fn count_found() -> usize {
    HANDLERS.iter().filter(|h| h.load(Ordering::Relaxed) != 0).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_has_one_entry_per_command_and_distinct_ids() {
        assert_eq!(TABLE.len(), COUNT);
        let mut ids: Vec<u64> = TABLE.iter().map(|t| t.1).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), COUNT);
        let mut rvas: Vec<usize> = TABLE.iter().map(|t| t.2).collect();
        rvas.sort_unstable();
        rvas.dedup();
        assert_eq!(rvas.len(), COUNT);
        assert_eq!(TABLE[N::CreateVehicleAsync as usize].3, 14);
    }

    #[test]
    fn a_handler_id_is_read_from_the_cold_block() {
        // The shape of 0x144a7e950 (_APPLY_VEHICLE_PRESET_BY_HASH).
        let mut code = [0xCCu8; 160];
        let body = [
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x38, // push rsi; push rdi; sub rsp, 38h
            0x83, 0x79, 0x10, 0x00, // cmp dword [rcx+10h], 0
            0x48, 0x8B, 0xF1, // mov rsi, rcx
            0x78, 0x35, // js +0x35 -> 0x44
        ];
        code[..body.len()].copy_from_slice(&body);
        let cold = [0x48, 0x8B, 0x06, 0x48, 0xB9, 0xCF, 0x9B, 0x5A, 0x5C, 0xE9, 0xA3, 0x41, 0x66];
        code[0x44..0x44 + cold.len()].copy_from_slice(&cold);
        // SAFETY: the buffer holds the 96 bytes and the block.
        let id = unsafe { handler_id(code.as_ptr() as usize) };
        assert_eq!(id, Some(0x6641_A3E9_5C5A_9BCF));
    }
}
