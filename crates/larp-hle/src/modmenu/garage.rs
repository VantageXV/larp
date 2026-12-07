//! Jason's garage: the car the player is in made Jason's personal vehicle.
//!
//! Not wired yet: the swap calls the story scripts' own functions, and the
//! two commands it needs are still being identified.

use super::game::Ent;

/// Starts replacing Jason's personal vehicle with `vehicle`.
pub(super) fn start(_me: Ent, vehicle: Option<Ent>) {
    if vehicle.is_none() {
        super::status("Get in the car first");
        return;
    }
    super::status("Garage swap is not in this build yet");
}
