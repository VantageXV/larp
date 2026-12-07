# Story menu

A mod menu for the single-player game, inside larp (no separate injector), for
the game build 1.0.2.1 only. It is drawn in the overlay's side panel and works
through the game's own script commands. It lives on the local branch
`modmenu-2026-12-07` and is not meant for upstream larp.

Not checked in the game yet: everything below is what the code does, not
something seen running.

## Opening it

| | Keyboard | Pad |
|---|---|---|
| Open / close | F4 | right shoulder + d-pad left |
| Move | arrow keys or numpad 8 / 2 / 4 / 6 | d-pad |
| Select | Enter or numpad 5 | A |
| Back | Esc or numpad 0 | B |

While it is open only those keys and buttons are kept from the game, so you can
still walk and drive. Backspace is left alone (MFG Unlocker uses it).

## Pages

- **Player**: god mode, never wanted, clear wanted level, heal, police ignore
  you, everyone ignores you, no ragdoll, infinite ammo clip, seatbelt (stay on
  bikes), invisible.
- **Vehicles**
  - *Spawn a vehicle*: every vehicle model of the game (327), by class. While
    the cursor rests on a model, a live 3D preview stands in front of you,
    turning slowly (frozen, locked, indestructible). Enter spawns it.
  - *Variants*: each model's page lists "Standard" and every preset the game
    applies to it (police, taxi, gang and mission versions, liveries). Each is
    previewed and spawned the same way, e.g. "Valiant Tempesta (police)" under
    Tempesta. Variants have their name where one is known (281 presets),
    otherwise "Variant n"; the preset's hash is shown beside it.
  - Options: spawn inside, 3D preview on or off, replace the last spawned
    vehicle, indestructible vehicle.
  - *Current vehicle*: repair, clean, flip upright, boost, stop, indestructible,
    lock or unlock the doors, keep it (yours, not stolen), delete it.
  - *Jason's garage*: see below.
- **World**: hour, freeze time, weather (and back to the game's), game speed,
  traffic and pedestrian density.
- **Teleport**: to the map's waypoint; save up to 8 positions for the session
  and go back to them.

Vehicles the menu makes are left to the game like any other car.

## Jason's garage

Makes the car you are in Jason's personal vehicle, kept in his garage, through
the story's own scripts (the same steps the game takes when it gives Jason a
car):

1. Play as Jason and get in the car you want (any model or variant).
2. Vehicles > Jason's garage > "Replace Jason's personal vehicle", then press
   Enter (A) a second time to confirm. Moving away cancels the first press.
3. Stay in the car until the status line says "Done". It should take a second
   or two, and gives up after about ten seconds, saying why.
4. Save the game to keep it. The menu never saves.

Things to know:

- The car it replaces may leave Jason's garage.
- Jason only: as Lucia it refuses.
- Its steps run on the main story's script, which owns the garage. If that
  script does not run while the swap waits, it says "Jason's garage did not
  answer" and nothing changes.
- If one of the story's functions does not come back as expected, the swap is
  turned off for the rest of the session ("the swap is off (see the log)") and
  the calling script is put back as it was.
- Back up your save first if you want to be able to undo it.

## Settings

- `LARP_MODMENU=0`: no menu at all (nothing is hooked).
- `LARP_MODMENU_DUMP=0`: stop writing the preset records read from vehicles to
  the log.

Log lines start with `story menu:`; the garage swap logs each step it takes.

## Credits and licences

- ScriptHook VI (modpapi/scripthook-vi), native database: the command ids,
  addresses and argument layouts used, and the variant names
  (`nativedb/db/1794606036/names/vehicle_presets.tsv`). CC BY 4.0,
  https://creativecommons.org/licenses/by/4.0/. Changed: presets with no
  display text are named from their id, police presets are marked "(police)",
  and the table is converted to Rust (`crates/larp-hle/src/modmenu/names.rs`).
- ScriptHook VI trainer (GPL-3.0-or-later): the vehicle list
  (`trainer_models.inc`), the garage swap ("Replace Jason's personal
  vehicle": its steps, the vehicle service and item serial lookups) and the way
  of calling script functions.
- vicehook (MIT): how vehicles are made (the asynchronous creation task).
- larp itself is GPL-3.0-or-later.
