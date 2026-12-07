//! The story menu's pages, cursor and panel.

use std::collections::HashMap;

use larp_gpu::overlay::{Band, Panel, Row, Span, Tone};

use super::{Command, Wants, models};

/// Columns of the panel and rows of a page shown at once.
const COLUMNS: u16 = 46;
const VISIBLE: usize = 14;

/// A page of the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Main,
    Player,
    Vehicles,
    Classes,
    /// The models of a class (its index in [`models::CLASSES`]).
    Models(usize),
    /// The variants of a model (its index in [`models::MODELS`]).
    Variants(usize),
    Current,
    World,
    Teleport,
    Garage,
}

impl Page {
    fn title(self) -> String {
        match self {
            Page::Main => "Story menu".into(),
            Page::Player => "Player".into(),
            Page::Vehicles => "Vehicles".into(),
            Page::Classes => "Spawn a vehicle".into(),
            Page::Models(c) => models::CLASSES[c].into(),
            Page::Variants(m) => format!("{} variants", models::MODELS[m].label),
            Page::Current => "Current vehicle".into(),
            Page::World => "World".into(),
            Page::Teleport => "Teleport".into(),
            Page::Garage => "Jason's garage".into(),
        }
    }
}

/// An option held on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Flag {
    God,
    NeverWanted,
    PoliceIgnore,
    EveryoneIgnore,
    NoRagdoll,
    InfiniteClip,
    Seatbelt,
    Invisible,
    FreezeTime,
    VehicleGod,
    SpawnInside,
    Preview,
    ReplaceLast,
}

fn flag(w: &mut Wants, f: Flag) -> &mut bool {
    match f {
        Flag::God => &mut w.god,
        Flag::NeverWanted => &mut w.never_wanted,
        Flag::PoliceIgnore => &mut w.police_ignore,
        Flag::EveryoneIgnore => &mut w.everyone_ignore,
        Flag::NoRagdoll => &mut w.no_ragdoll,
        Flag::InfiniteClip => &mut w.infinite_clip,
        Flag::Seatbelt => &mut w.seatbelt,
        Flag::Invisible => &mut w.invisible,
        Flag::FreezeTime => &mut w.freeze_time,
        Flag::VehicleGod => &mut w.vehicle_god,
        Flag::SpawnInside => &mut w.spawn_inside,
        Flag::Preview => &mut w.preview_on,
        Flag::ReplaceLast => &mut w.replace_last,
    }
}

/// A value picked from a list with left and right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Setting {
    Hour,
    Weather,
    TimeScale,
    Traffic,
    Peds,
}

/// Weather types: a label and the name the title hashes (`joaat`).
pub(super) const WEATHERS: [(&str, &str); 16] = [
    ("Clear", "AM_Clear"),
    ("Sunny", "SUNNY"),
    ("Clouds", "CLOUDS"),
    ("Overcast", "OVERCAST"),
    ("Dark overcast", "OVERCASTDARK"),
    ("High pressure", "HIGHPRESSURE"),
    ("Misty", "MISTY"),
    ("Fog", "FOG"),
    ("Drizzle", "DRIZZLE"),
    ("Shower", "SHOWER"),
    ("Rain", "RAIN"),
    ("Thunder", "THUNDER"),
    ("Thunderstorm", "THUNDERSTORM"),
    ("Hail", "HAIL"),
    ("Hurricane", "HURRICANE"),
    ("Sandstorm", "SandStorm"),
];

/// Game speeds and densities offered.
const SCALES: [(&str, f32); 4] = [("Normal", 1.0), ("75%", 0.75), ("50%", 0.5), ("25%", 0.25)];
const DENSITIES: [(&str, f32); 3] = [("Normal", 1.0), ("Low", 0.3), ("None", 0.0)];

/// The `joaat` hash the title gives names (ASCII, lowercased).
pub(super) const fn joaat(name: &str) -> u32 {
    let bytes = name.as_bytes();
    let mut h: u32 = 0;
    let mut i = 0;
    while i < bytes.len() {
        h = h.wrapping_add(bytes[i].to_ascii_lowercase() as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// What a row does.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Act {
    Open(Page),
    Toggle(Flag),
    Choose(Setting),
    Run(Command),
    /// A model: select spawns it, right opens its variants.
    Model(usize),
    Variant(usize, Option<u32>),
    Info,
}

struct Item {
    label: String,
    value: Option<(String, Tone)>,
    act: Act,
}

fn item(label: impl Into<String>, act: Act) -> Item {
    Item { label: label.into(), value: None, act }
}

fn valued(label: impl Into<String>, value: impl Into<String>, tone: Tone, act: Act) -> Item {
    Item { label: label.into(), value: Some((value.into(), tone)), act }
}

/// A key or button's meaning to the menu (bits).
pub(super) mod action {
    pub const TOGGLE: u32 = 1;
    pub const UP: u32 = 2;
    pub const DOWN: u32 = 4;
    pub const LEFT: u32 = 8;
    pub const RIGHT: u32 = 16;
    pub const SELECT: u32 = 32;
    pub const BACK: u32 = 64;
}

pub(super) struct Menu {
    pub(super) open: bool,
    /// The pages opened, each with its cursor; the last one shows.
    stack: Vec<(Page, usize)>,
    /// The first row shown of the page.
    top: usize,
    pub(super) wants: Wants,
    hour: u32,
    weather: usize,
    scale: usize,
    traffic: usize,
    peds: usize,
    pub(super) commands: Vec<Command>,
    pub(super) status: String,
    pub(super) in_vehicle: bool,
    pub(super) jason: bool,
    /// Whether the game side has done its work since the menu opened.
    pub(super) live: bool,
    pub(super) broken: bool,
    pub(super) presets: HashMap<usize, Vec<u32>>,
    pub(super) saved: Vec<[f32; 3]>,
    /// The preset names known, by hash.
    pub(super) names: HashMap<u32, &'static str>,
    /// The garage swap pressed once: the next press of it confirms.
    armed: bool,
}

impl Default for Menu {
    fn default() -> Self {
        Menu {
            open: false,
            stack: vec![(Page::Main, 0)],
            top: 0,
            wants: Wants::default(),
            hour: 12,
            weather: 1,
            scale: 0,
            traffic: 0,
            peds: 0,
            commands: Vec::new(),
            status: String::new(),
            in_vehicle: false,
            jason: false,
            live: false,
            broken: false,
            presets: HashMap::new(),
            saved: Vec::new(),
            names: super::preset_names(),
            armed: false,
        }
    }
}

impl Menu {
    fn page(&self) -> Page {
        self.stack.last().map_or(Page::Main, |&(p, _)| p)
    }

    fn cursor(&self) -> usize {
        self.stack.last().map_or(0, |&(_, c)| c)
    }

    fn set_cursor(&mut self, c: usize) {
        if let Some(last) = self.stack.last_mut() {
            last.1 = c;
        }
    }

    fn on_off(&self, f: Flag) -> (String, Tone) {
        let mut w = self.wants;
        if *flag(&mut w, f) { ("On".into(), Tone::Now) } else { ("Off".into(), Tone::Dim) }
    }

    fn toggle(&self, label: &str, f: Flag) -> Item {
        let (v, t) = self.on_off(f);
        valued(label, v, t, Act::Toggle(f))
    }

    fn setting_value(&self, s: Setting) -> String {
        match s {
            Setting::Hour => format!("< {:02}:00 >", self.hour),
            Setting::Weather => format!("< {} >", WEATHERS[self.weather].0),
            Setting::TimeScale => format!("< {} >", SCALES[self.scale].0),
            Setting::Traffic => format!("< {} >", DENSITIES[self.traffic].0),
            Setting::Peds => format!("< {} >", DENSITIES[self.peds].0),
        }
    }

    fn choose(&self, label: &str, s: Setting) -> Item {
        valued(label, self.setting_value(s), Tone::Value, Act::Choose(s))
    }

    /// The variant label of a preset (its name if known, else its place).
    fn variant_label(&self, i: usize, hash: u32) -> String {
        match self.names.get(&hash) {
            Some(name) => (*name).to_string(),
            None => format!("Variant {}", i + 1),
        }
    }

    fn items(&self, page: Page) -> Vec<Item> {
        match page {
            Page::Main => vec![
                item("Player", Act::Open(Page::Player)),
                item("Vehicles", Act::Open(Page::Vehicles)),
                item("World", Act::Open(Page::World)),
                item("Teleport", Act::Open(Page::Teleport)),
            ],
            Page::Player => vec![
                self.toggle("God mode", Flag::God),
                self.toggle("Never wanted", Flag::NeverWanted),
                item("Clear wanted level", Act::Run(Command::ClearWanted)),
                item("Heal", Act::Run(Command::Heal)),
                self.toggle("Police ignore you", Flag::PoliceIgnore),
                self.toggle("Everyone ignores you", Flag::EveryoneIgnore),
                self.toggle("No ragdoll", Flag::NoRagdoll),
                self.toggle("Infinite ammo clip", Flag::InfiniteClip),
                self.toggle("Seatbelt (stay on bikes)", Flag::Seatbelt),
                self.toggle("Invisible", Flag::Invisible),
            ],
            Page::Vehicles => vec![
                valued("Spawn a vehicle", models::MODELS.len().to_string(), Tone::Dim, Act::Open(Page::Classes)),
                if self.in_vehicle {
                    item("Current vehicle", Act::Open(Page::Current))
                } else {
                    valued("Current vehicle", "not in one", Tone::Dim, Act::Open(Page::Current))
                },
                item("Jason's garage", Act::Open(Page::Garage)),
                self.toggle("Spawn inside", Flag::SpawnInside),
                self.toggle("3D preview", Flag::Preview),
                self.toggle("Replace last spawned", Flag::ReplaceLast),
                self.toggle("Indestructible vehicle", Flag::VehicleGod),
            ],
            Page::Classes => models::CLASSES
                .iter()
                .enumerate()
                .filter(|&(_, &c)| super::spawnable_class(c))
                .map(|(i, &c)| {
                    let n = models::MODELS.iter().filter(|m| m.class == c).count();
                    valued(c, n.to_string(), Tone::Dim, Act::Open(Page::Models(i)))
                })
                .collect(),
            Page::Models(c) => models::MODELS
                .iter()
                .enumerate()
                .filter(|(_, m)| m.class == models::CLASSES[c])
                .map(|(i, m)| match self.presets.get(&i) {
                    Some(p) if !p.is_empty() => valued(
                        m.label,
                        format!("{} variant{} >", p.len(), if p.len() == 1 { "" } else { "s" }),
                        Tone::Value,
                        Act::Model(i),
                    ),
                    _ => item(m.label, Act::Model(i)),
                })
                .collect(),
            Page::Variants(m) => {
                let mut rows = vec![item("Standard", Act::Variant(m, None))];
                match self.presets.get(&m) {
                    Some(list) => rows.extend(list.iter().enumerate().map(|(i, &h)| {
                        valued(self.variant_label(i, h), format!("{h:08X}"), Tone::Dim, Act::Variant(m, Some(h)))
                    })),
                    None => rows.push(valued("Variants", "loading...", Tone::Dim, Act::Info)),
                }
                rows
            }
            Page::Current => vec![
                item("Repair", Act::Run(Command::Repair)),
                item("Clean", Act::Run(Command::Clean)),
                item("Flip upright", Act::Run(Command::Flip)),
                item("Boost", Act::Run(Command::Boost)),
                item("Stop", Act::Run(Command::Stop)),
                self.toggle("Indestructible", Flag::VehicleGod),
                item("Lock doors", Act::Run(Command::Lock(true))),
                item("Unlock doors", Act::Run(Command::Lock(false))),
                item("Keep it (yours, not stolen)", Act::Run(Command::KeepIt)),
                item("Delete it", Act::Run(Command::DeleteVehicle)),
            ],
            Page::World => vec![
                self.choose("Hour", Setting::Hour),
                self.toggle("Freeze time", Flag::FreezeTime),
                self.choose("Weather", Setting::Weather),
                item("Weather back to the game's", Act::Run(Command::ClearWeather)),
                self.choose("Game speed", Setting::TimeScale),
                self.choose("Traffic", Setting::Traffic),
                self.choose("Pedestrians", Setting::Peds),
            ],
            Page::Teleport => {
                let mut rows = vec![
                    item("To the map's waypoint", Act::Run(Command::ToWaypoint)),
                    item("Save this position", Act::Run(Command::SavePlace)),
                ];
                rows.extend(self.saved.iter().enumerate().map(|(i, p)| {
                    valued(
                        format!("Saved position {}", i + 1),
                        format!("{:.0}, {:.0}", p[0], p[1]),
                        Tone::Dim,
                        Act::Run(Command::GoToPlace(i)),
                    )
                }));
                rows
            }
            Page::Garage => {
                const REPLACE: &str = "Replace Jason's personal vehicle";
                let swap = if !super::GARAGE_READY.load(std::sync::atomic::Ordering::Relaxed) {
                    valued(REPLACE, "not available", Tone::Dim, Act::Info)
                } else if !self.jason {
                    valued(REPLACE, "play as Jason", Tone::Dim, Act::Run(Command::GarageSwap))
                } else if !self.in_vehicle {
                    valued(REPLACE, "get in a car", Tone::Dim, Act::Run(Command::GarageSwap))
                } else if self.armed {
                    valued("Press Enter again to confirm", "sure?", Tone::Later, Act::Run(Command::GarageSwap))
                } else {
                    item(REPLACE, Act::Run(Command::GarageSwap))
                };
                vec![
                    item("Makes the car you are in Jason's", Act::Info),
                    item("personal vehicle, kept in his garage.", Act::Info),
                    swap,
                    item("The car it replaces may leave his garage.", Act::Info),
                    item("Save the game afterwards to keep it.", Act::Info),
                ]
            }
        }
    }

    /// The preview the menu points at: the model (and variant) under the
    /// cursor, while the menu is open and the preview on.
    pub(super) fn pointed(&self) -> Option<(usize, Option<u32>)> {
        if !self.open || !self.wants.preview_on {
            return None;
        }
        let items = self.items(self.page());
        match items.get(self.cursor()).map(|i| i.act) {
            Some(Act::Model(m)) => Some((m, None)),
            Some(Act::Variant(m, p)) => Some((m, p)),
            // The variants page before they are known: the model, to learn them.
            Some(Act::Info) => match self.page() {
                Page::Variants(m) => Some((m, None)),
                _ => None,
            },
            _ => None,
        }
    }

    /// One press (or repeat) of `act` (an [`action`] bit).
    pub(super) fn press(&mut self, act: u32) {
        // Any press but the confirming one takes a first garage press back.
        let armed = std::mem::take(&mut self.armed);
        if act == action::TOGGLE {
            self.open = !self.open;
            return;
        }
        if !self.open {
            return;
        }
        let items = self.items(self.page());
        let n = items.len().max(1);
        let cursor = self.cursor().min(n - 1);
        let current = items.get(cursor).map(|i| i.act);
        if act == action::SELECT && current == Some(Act::Run(Command::GarageSwap)) && self.jason && self.in_vehicle {
            if armed {
                self.commands.push(Command::GarageSwap);
                self.status = "Checking Jason's garage...".into();
            } else {
                self.armed = true;
                self.status = "Press Enter (A) again to replace his car".into();
            }
            return;
        }
        match act {
            action::UP => self.set_cursor((cursor + n - 1) % n),
            action::DOWN => self.set_cursor((cursor + 1) % n),
            action::LEFT | action::RIGHT => {
                let step: i32 = if act == action::RIGHT { 1 } else { -1 };
                match current {
                    Some(Act::Choose(s)) => self.change(s, step),
                    Some(Act::Toggle(f)) => *flag(&mut self.wants, f) = act == action::RIGHT,
                    Some(Act::Model(m)) if act == action::RIGHT => self.open_page(Page::Variants(m)),
                    _ if act == action::LEFT => self.back(),
                    _ => {}
                }
            }
            action::SELECT => match current {
                Some(Act::Open(p)) => self.open_page(p),
                Some(Act::Toggle(f)) => {
                    let v = flag(&mut self.wants, f);
                    *v = !*v;
                }
                Some(Act::Choose(s)) => self.change(s, 1),
                Some(Act::Run(c)) => self.commands.push(c),
                Some(Act::Model(m)) => self.commands.push(Command::Spawn { model: m, preset: None }),
                Some(Act::Variant(m, p)) => self.commands.push(Command::Spawn { model: m, preset: p }),
                Some(Act::Info) | None => {}
            },
            action::BACK => self.back(),
            _ => {}
        }
        self.scroll();
    }

    fn open_page(&mut self, page: Page) {
        self.stack.push((page, 0));
        self.top = 0;
    }

    fn back(&mut self) {
        if self.stack.len() > 1 {
            self.stack.pop();
            self.top = 0;
            self.scroll();
        } else {
            self.open = false;
        }
    }

    /// Keeps the cursor's row in view.
    fn scroll(&mut self) {
        let c = self.cursor();
        if c < self.top {
            self.top = c;
        } else if c >= self.top + VISIBLE {
            self.top = c + 1 - VISIBLE;
        }
    }

    fn change(&mut self, s: Setting, step: i32) {
        let turn = |v: usize, n: usize| ((v as i32 + step).rem_euclid(n as i32)) as usize;
        match s {
            Setting::Hour => {
                self.hour = turn(self.hour as usize, 24) as u32;
                self.commands.push(Command::SetHour(self.hour));
            }
            Setting::Weather => {
                self.weather = turn(self.weather, WEATHERS.len());
                self.commands.push(Command::SetWeather(joaat(WEATHERS[self.weather].1)));
            }
            Setting::TimeScale => {
                self.scale = turn(self.scale, SCALES.len());
                self.wants.time_scale = SCALES[self.scale].1;
            }
            Setting::Traffic => {
                self.traffic = turn(self.traffic, DENSITIES.len());
                self.wants.traffic = DENSITIES[self.traffic].1;
            }
            Setting::Peds => {
                self.peds = turn(self.peds, DENSITIES.len());
                self.wants.peds = DENSITIES[self.peds].1;
            }
        }
    }

    /// The panel as the menu stands.
    pub(super) fn panel(&self) -> Panel {
        let span = |column: u16, text: String, tone: Tone| Span { column, text, tone };
        let row = |band: Band, spans: Vec<Span>| Row { band, spans };
        let page = self.page();
        let items = self.items(page);
        let cursor = self.cursor().min(items.len().saturating_sub(1));
        let mut rows = Vec::with_capacity(VISIBLE + 6);
        let crumb = if self.stack.len() > 1 { "Story menu".to_string() } else { "F4".to_string() };
        rows.push(row(
            Band::Title,
            vec![span(1, page.title(), Tone::Heading), span(COLUMNS - 1 - crumb.len() as u16, crumb, Tone::Dim)],
        ));
        rows.push(row(Band::Rule, Vec::new()));
        let top = self.top.min(items.len().saturating_sub(1));
        for (i, it) in items.iter().enumerate().skip(top).take(VISIBLE) {
            let selected = i == cursor;
            let marker = match it.act {
                Act::Open(_) => " >",
                _ => "",
            };
            let tone = if matches!(it.act, Act::Info) { Tone::Dim } else { Tone::Text };
            let mut spans = vec![span(1, format!("{}{marker}", it.label), tone)];
            if let Some((v, t)) = &it.value {
                spans.push(span(COLUMNS - 1 - larp_core::i18n::display_width(v) as u16, v.clone(), *t));
            }
            rows.push(row(if selected { Band::Selected } else { Band::Plain }, spans));
        }
        if items.len() > VISIBLE {
            let more = format!("{} of {}", cursor + 1, items.len());
            rows.push(row(Band::Plain, vec![span(COLUMNS - 1 - more.len() as u16, more, Tone::Dim)]));
        }
        rows.push(row(Band::Rule, Vec::new()));
        let status = if self.broken {
            "Stopped after an error (see the log)".to_string()
        } else if !self.live {
            "Waiting for the game world...".to_string()
        } else {
            self.status.clone()
        };
        rows.push(row(Band::Plain, vec![span(1, status, Tone::Later)]));
        let hint = match page {
            Page::Models(_) => "Enter spawn  Right variants  Esc back",
            Page::Variants(_) => "Enter spawn this variant  Esc back",
            _ => "Arrows move  Enter select  Esc back",
        };
        rows.push(row(Band::Plain, vec![span(1, hint.to_string(), Tone::Dim)]));
        Panel { columns: COLUMNS, rows }.fit(COLUMNS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joaat_matches_the_titles_weather_hashes() {
        // Hashes the title's scripts pass for these weathers.
        assert_eq!(joaat("SUNNY"), 0x614A_1F91);
        assert_eq!(joaat("CLOUDS"), 0x30FD_AF5C);
        assert_eq!(joaat("AM_Clear"), 0xCF3A_0F21);
        assert_eq!(joaat("SandStorm"), 0xB17F_6111);
        assert_eq!(joaat("THUNDERSTORM"), 0x7C1C_4A13);
    }

    #[test]
    fn every_page_has_rows_and_the_cursor_wraps() {
        let mut m = Menu { open: true, ..Menu::default() };
        for page in [Page::Main, Page::Player, Page::Vehicles, Page::Classes, Page::Current, Page::World, Page::Teleport, Page::Garage] {
            assert!(!m.items(page).is_empty(), "{page:?}");
        }
        m.press(action::UP);
        assert_eq!(m.cursor(), m.items(Page::Main).len() - 1);
        m.press(action::DOWN);
        assert_eq!(m.cursor(), 0);
    }

    #[test]
    fn a_model_under_the_cursor_is_previewed_and_spawned() {
        let mut m = Menu { open: true, ..Menu::default() };
        m.wants.preview_on = true;
        m.press(action::DOWN); // Vehicles
        m.press(action::SELECT);
        m.press(action::SELECT); // Spawn a vehicle: the classes
        m.press(action::SELECT); // the first class's models
        let Page::Models(c) = m.page() else { panic!("{:?}", m.page()) };
        let first = models::MODELS.iter().position(|x| x.class == models::CLASSES[c]).expect("a model");
        assert_eq!(m.pointed(), Some((first, None)));
        m.press(action::SELECT);
        assert_eq!(m.commands, vec![Command::Spawn { model: first, preset: None }]);
        m.presets.insert(first, vec![0x1234_5678]);
        m.press(action::RIGHT);
        assert_eq!(m.page(), Page::Variants(first));
        m.press(action::DOWN);
        assert_eq!(m.pointed(), Some((first, Some(0x1234_5678))));
        m.press(action::BACK);
        m.press(action::BACK);
        m.press(action::BACK);
        m.press(action::BACK);
        assert!(m.open);
        m.press(action::BACK);
        assert!(!m.open);
    }

    #[test]
    fn the_garage_swap_needs_a_second_press() {
        // As if the swap were available (no other test reads this).
        super::super::GARAGE_READY.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut m = Menu { open: true, jason: true, in_vehicle: true, ..Menu::default() };
        m.open_page(Page::Garage);
        let row = m.items(Page::Garage).iter().position(|i| i.act == Act::Run(Command::GarageSwap));
        m.set_cursor(row.expect("the swap row"));
        m.press(action::SELECT);
        assert!(m.commands.is_empty() && m.armed);
        // Moving away takes the first press back.
        m.press(action::DOWN);
        m.press(action::UP);
        assert!(!m.armed);
        m.press(action::SELECT);
        m.press(action::SELECT);
        assert_eq!(m.commands, vec![Command::GarageSwap]);
    }

    #[test]
    fn the_panel_fits_its_columns() {
        let mut m = Menu { open: true, ..Menu::default() };
        for _ in 0..3 {
            m.press(action::SELECT);
        }
        let p = m.panel();
        assert!(p.columns >= COLUMNS);
        assert!(p.rows.len() <= VISIBLE + 6);
    }
}
