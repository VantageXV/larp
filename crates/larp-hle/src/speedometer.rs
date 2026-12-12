//! A speedometer while the player is in a vehicle (the settings'
//! `speedometer` and `speed_units`; off by default), in the bottom right
//! corner of the output, drawn as a text panel of the overlay
//! (`larp_gpu::overlay::show_speed`).
//!
//! VODKA port of larp-fast's speedometer: the figure and its unit only. The
//! painted styles (dial, arc, bar), the background colour, size and place
//! options are not carried over (VODKA's overlay draws text panels only).
//!
//! The speed is how fast the vehicle's position moves: a thread of ours
//! reads it twenty times a second (`crate::vehicle::vehicle_position`, the
//! same field `GET_ENTITY_COORDS` reads) and divides the path over the last
//! half second by its time, smoothed. It reads only; nothing of the title's
//! is called or written. It shows nothing on foot, out of play (front end,
//! pause, map), while a camera other than the gameplay one shows, on
//! another build than 1.0.2.1, or when the position jumps (a teleport, a
//! load).

use std::collections::VecDeque;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::time::{Duration, Instant};

use larp_gpu::overlay::{Band, Panel, Row, Span, Tone};

/// A unit the speed is shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Units {
    Mph = 0,
    Kmh = 1,
    Knots = 2,
}

impl Units {
    pub fn from_u8(v: u8) -> Units {
        match v {
            1 => Units::Kmh,
            2 => Units::Knots,
            _ => Units::Mph,
        }
    }

    /// Metres a second in this unit.
    pub fn of(self, metres_a_second: f32) -> f32 {
        metres_a_second
            * match self {
                Units::Mph => 3600.0 / 1609.344,
                Units::Kmh => 3.6,
                Units::Knots => 3600.0 / 1852.0,
            }
    }

    pub fn label(self) -> &'static str {
        match self {
            Units::Mph => "mph",
            Units::Kmh => "km/h",
            Units::Knots => "kn",
        }
    }
}

static SHOWN: AtomicBool = AtomicBool::new(false);
static UNITS: AtomicU8 = AtomicU8::new(Units::Mph as u8);

/// Turns the speedometer on or off (from the next reading).
pub fn set(on: bool) {
    SHOWN.store(on, Relaxed);
    if on {
        start();
    } else {
        larp_gpu::overlay::hide_speed();
    }
}

/// Picks the unit the speed is shown in.
pub fn set_units(units: Units) {
    UNITS.store(units as u8, Relaxed);
}

pub fn shown() -> bool {
    SHOWN.load(Relaxed)
}

pub fn units() -> Units {
    Units::from_u8(UNITS.load(Relaxed))
}

/// The row of the F10 menu: on, and in which unit.
pub fn status() -> String {
    if !shown() {
        return String::new();
    }
    format!("on, in {}", units().label())
}

/// How often the position is read.
const PERIOD: Duration = Duration::from_millis(50);
/// The time the speed is taken over, and the least of it that gives one.
const WINDOW: f32 = 0.5;
const LEAST: f32 = 0.15;
/// Faster than this between two readings is a jump, not driving (about
/// 1,100 km/h).
const JUMP: f32 = 300.0;
/// The share of a new speed taken into the smoothed one at each reading.
const SMOOTHING: f32 = 0.35;

/// The speed from positions read over time.
#[derive(Debug, Default)]
pub struct Tracker {
    /// (seconds, position), oldest first, over the last [`WINDOW`].
    samples: VecDeque<(f32, [f32; 3])>,
    smoothed: Option<f32>,
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

impl Tracker {
    /// A position read at `t` seconds (`None`: not in a vehicle, which
    /// forgets what was read); the speed in metres a second, once there is
    /// one.
    pub fn push(&mut self, t: f32, at: Option<[f32; 3]>) -> Option<f32> {
        let Some(at) = at else {
            self.reset();
            return None;
        };
        if let Some(&(t0, last)) = self.samples.back() {
            let dt = t - t0;
            // A jump, or time going back: start again from here.
            if dt <= 0.0 || distance(at, last) / dt.max(1e-3) > JUMP {
                self.reset();
            }
        }
        self.samples.push_back((t, at));
        while self.samples.len() > 2 && self.samples.front().is_some_and(|&(t0, _)| t - t0 > WINDOW) {
            self.samples.pop_front();
        }
        let &(t0, _) = self.samples.front()?;
        let dt = t - t0;
        if dt < LEAST {
            return self.smoothed;
        }
        // Along the path read, not straight across: a corner taken within
        // the window is not shortened.
        let path: f32 = self.samples.iter().zip(self.samples.iter().skip(1)).map(|(a, b)| distance(a.1, b.1)).sum();
        let speed = path / dt;
        let s = match self.smoothed {
            Some(old) => old + (speed - old) * SMOOTHING,
            None => speed,
        };
        self.smoothed = Some(s);
        Some(s)
    }

    pub fn reset(&mut self) {
        self.samples.clear();
        self.smoothed = None;
    }
}

/// The speed as shown: whole units, never negative, at most 9999.
pub fn shown_figure(metres_a_second: f32, units: Units) -> u32 {
    units.of(metres_a_second).max(0.0).round().min(9999.0) as u32
}

/// The panel for `figure` in `units`: the figure twice the size, its unit
/// on its baseline.
fn panel(figure: u32, units: Units) -> Panel {
    let text = format!("{figure:>4}");
    // A head row's first span takes two columns a character.
    let unit_at = 1 + 2 * text.chars().count() as u16 + 1;
    let columns = unit_at + units.label().len() as u16 + 1;
    Panel {
        columns,
        rows: vec![Row {
            band: Band::Head,
            spans: vec![
                Span { column: 1, text, tone: Tone::Value },
                Span { column: unit_at, text: units.label().to_string(), tone: Tone::Dim },
            ],
        }],
    }
}

/// Starts the reading thread, once.
fn start() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new().name("larp speedometer".into()).spawn(|| {
            let start = Instant::now();
            let mut tracker = Tracker::default();
            // What was put up last.
            let mut last: Option<(u32, Units)> = None;
            loop {
                if !shown() {
                    tracker.reset();
                    last = None;
                    larp_gpu::overlay::hide_speed();
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
                let at = std::panic::catch_unwind(crate::vehicle::vehicle_position).ok().flatten();
                match tracker.push(start.elapsed().as_secs_f32(), at) {
                    Some(v) => {
                        let now = (shown_figure(v, units()), units());
                        if last != Some(now) || !larp_gpu::overlay::speed_shown() {
                            larp_gpu::overlay::show_speed(panel(now.0, now.1));
                            last = Some(now);
                        }
                    }
                    None if at.is_some() => {}
                    None => {
                        if last.take().is_some() {
                            larp_gpu::overlay::hide_speed();
                        }
                    }
                }
                std::thread::sleep(PERIOD);
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "speedometer: its thread did not start, it stays hidden");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_convert_from_metres_a_second() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
        assert!(close(Units::Kmh.of(10.0), 36.0));
        assert!(close(Units::Mph.of(26.8224), 60.0));
        assert!(close(Units::Knots.of(1852.0 / 3600.0), 1.0));
        assert_eq!(shown_figure(27.7778, Units::Kmh), 100);
        assert_eq!(shown_figure(-1.0, Units::Mph), 0);
        assert_eq!(shown_figure(1.0e6, Units::Kmh), 9999);
    }

    #[test]
    fn a_steady_drive_reads_its_speed() {
        let mut t = Tracker::default();
        let mut last = None;
        for i in 0..40 {
            let s = i as f32 * 0.05;
            last = t.push(s, Some([20.0 * s, 5.0, 1.0]));
        }
        assert!((last.unwrap() - 20.0).abs() < 0.01, "{last:?}");
    }

    #[test]
    fn a_jump_starts_again() {
        let mut t = Tracker::default();
        for i in 0..20 {
            let s = i as f32 * 0.05;
            t.push(s, Some([10.0 * s, 0.0, 0.0]));
        }
        assert_eq!(t.push(1.0, Some([1000.0, 0.0, 0.0])), None);
    }

    #[test]
    fn the_panel_fits_its_text() {
        let p = panel(88, Units::Kmh);
        assert_eq!(p.rows.len(), 1);
        assert!(p.columns >= 1 + 8 + 1 + 4);
    }
}
