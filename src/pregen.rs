//! Chunk pregeneration (`/pregen`), ported from Horizon.
//!
//! The command's planning and task state are independent of the world
//! implementation: [`Pregen`] cuts a square or circle of chunks into strips
//! and advances a bounded band a row at a time, [`PregenSession`] keeps the
//! `/pregen start|status|pause|continue|cancel` task and reports progress
//! every five seconds, and [`Host`] is the boundary the world server fills
//! in: it lights chunks, accepts the current band and can describe what a
//! stalled row is waiting for.
//!
//! Torch's single-player world library (`torch-world`, wrapping SteelMC at
//! the pinned revision) has no pregeneration ABI: it cannot be handed a band
//! of chunks to generate, light and save ahead of the player. The planner,
//! command tree, parser and task lifecycle live here and are tested against
//! a fake host; actual chunk generation, lighting and saving need the world
//! library to expose that service. Nothing here claims chunks were saved.

use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How often a running task reports its progress.
pub const REPORT_EVERY: Duration = Duration::from_secs(5);
/// How long the band may stay put before the task logs what holds it.
pub const STALL: Duration = Duration::from_secs(30);
/// The largest radius the command accepts, in blocks (vanilla's integer
/// argument bound).
pub const MAX_RADIUS: u32 = 30_000_000;
/// The widest strip, in chunks.
const STRIP_WIDTH: i32 = 256;
/// How many chunks a band holds at least.
const BAND_CHUNKS: i32 = 1024;

static LAUNCH_PREGEN: AtomicBool = AtomicBool::new(false);
static OPTION_PREGEN: AtomicBool = AtomicBool::new(false);

/// Records `--pregen` from the command line: the setting is on for this run.
pub fn set_launch_enabled(on: bool) {
    LAUNCH_PREGEN.store(on, Ordering::Relaxed);
}

/// Whether `--pregen` was passed on the command line.
pub fn launch_enabled() -> bool {
    LAUNCH_PREGEN.load(Ordering::Relaxed)
}

/// Publish the saved `pregen` option for local-world startup.
pub fn set_option_enabled(on: bool) {
    OPTION_PREGEN.store(on, Ordering::Relaxed);
}

/// Whether the saved `pregen` option is on.
pub fn option_enabled() -> bool {
    OPTION_PREGEN.load(Ordering::Relaxed)
}

/// Whether `/pregen` should be offered: the saved option or `--pregen`.
pub fn enabled(option_on: bool) -> bool {
    option_on || launch_enabled()
}

/// Whether this run asks the local world server for pregeneration support (option or `--pregen`).
pub fn requested() -> bool {
    option_enabled() || launch_enabled()
}

/// The opt-in command's report-format tree, beside vanilla's exported report.
/// The server sends this to clients so they can complete the command too.
pub fn command_tree() -> serde_json::Value {
    let center = json!({"type": "argument", "parser": "minecraft:vec2", "executable": true});
    let shape = json!({"type": "literal", "executable": true, "children": {"center": center}});
    let mut children = serde_json::Map::new();
    children.insert(
        "start".into(),
        json!({
            "type": "literal", "children": {"radius": {
                "type": "argument", "parser": "brigadier:integer",
                "properties": {"min": 0, "max": MAX_RADIUS}, "executable": true,
                "children": {"square": shape, "circle": shape}
            }}
        }),
    );
    for name in ["status", "pause", "continue", "cancel"] {
        children.insert(name.into(), json!({"type": "literal", "executable": true}));
    }
    json!({"type": "root", "children": {"pregen": {
        "type": "literal",
        "permissions": {"type": "require", "permission": {"level": "gamemasters"}},
        "children": children
    }}})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Square,
    Circle,
}

impl Shape {
    pub fn name(self) -> &'static str {
        match self {
            Shape::Square => "square",
            Shape::Circle => "circle",
        }
    }
}

/// A band of chunks the world server should generate, light and keep until
/// the task advances past it. `circle` cuts corners off `Square` bands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Band {
    pub x0: i32,
    pub x1: i32,
    pub z0: i32,
    pub z1: i32,
    pub circle: Option<((i32, i32), i32)>,
}

/// The planned chunks of a square or circle, swept strip by strip from north
/// to south. Coordinates are chunks.
#[derive(Clone, Debug)]
pub struct Pregen {
    /// The centre chunk and the radius in chunks.
    pub center: (i32, i32),
    pub radius: i32,
    pub shape: Shape,
    /// The strips' columns, west to east.
    strips: Vec<(i32, i32)>,
    strip: usize,
    /// The band's first row: every row of the strip before it is done.
    row: i32,
    /// Chunks of the area lit so far, and in all.
    pub done: u64,
    pub total: u64,
}

impl Pregen {
    pub fn new(center: (i32, i32), radius: i32, shape: Shape) -> Self {
        let radius = radius.max(0);
        let (x0, width) = (center.0 - radius, 2 * radius + 1);
        let count = (width + STRIP_WIDTH - 1) / STRIP_WIDTH;
        // In i64: the product overflows for a radius of a few hundred
        // thousand chunks, as in Horizon.
        let edge = |i: i32| x0 + (i64::from(width) * i64::from(i) / i64::from(count)) as i32;
        let strips = (0..count).map(|i| (edge(i), edge(i + 1) - 1)).collect();
        let mut pregen = Self {
            center,
            radius,
            shape,
            strips,
            strip: 0,
            row: 0,
            done: 0,
            total: 0,
        };
        pregen.total = (center.1 - radius..=center.1 + radius)
            .map(|z| pregen.row_chunks(x0, x0 + width - 1, z))
            .sum();
        pregen.row = pregen.rows().map_or(0, |r| r.0);
        pregen
    }

    /// How far from the centre column the area reaches at `d` chunks from
    /// the centre row (or, the same, from the centre column), if it does.
    fn half_width(&self, d: i32) -> Option<i32> {
        let (r, d) = (i64::from(self.radius), i64::from(d));
        match self.shape {
            Shape::Square => (d.abs() <= r).then_some(self.radius),
            Shape::Circle => (d * d <= r * r).then(|| (r * r - d * d).isqrt() as i32),
        }
    }

    fn contains(&self, x: i32, z: i32) -> bool {
        self.half_width(z - self.center.1)
            .is_some_and(|h| (x - self.center.0).abs() <= h)
    }

    /// The area's chunks in columns `x0..=x1` of row `z`.
    fn row_chunks(&self, x0: i32, x1: i32, z: i32) -> u64 {
        self.half_width(z - self.center.1).map_or(0, |h| {
            let (lo, hi) = (x0.max(self.center.0 - h), x1.min(self.center.0 + h));
            (i64::from(hi) - i64::from(lo) + 1).max(0) as u64
        })
    }

    /// The first and last rows of the current strip that hold chunks of the
    /// area.
    fn rows(&self) -> Option<(i32, i32)> {
        let &(x0, x1) = self.strips.get(self.strip)?;
        let nearest = (x0 - self.center.0).max(self.center.0 - x1).max(0);
        let h = self.half_width(nearest)?;
        Some((self.center.1 - h, self.center.1 + h))
    }

    /// The band the world should hold now; none once every strip is done.
    pub fn band(&self) -> Option<Band> {
        let &(x0, x1) = self.strips.get(self.strip)?;
        let (_, last) = self.rows()?;
        let rows = (BAND_CHUNKS + (x1 - x0)) / (x1 - x0 + 1);
        Some(Band {
            x0,
            x1,
            z0: self.row,
            z1: (self.row + rows - 1).min(last),
            circle: (self.shape == Shape::Circle).then_some((self.center, self.radius)),
        })
    }

    /// Move past the band's first rows once all their chunks are `lit`.
    /// Returns whether the band moved.
    pub fn advance(&mut self, mut lit: impl FnMut(i32, i32) -> bool) -> bool {
        let mut moved = false;
        while let (Some(&(x0, x1)), Some((_, last))) = (self.strips.get(self.strip), self.rows()) {
            let z = self.row;
            if !(x0..=x1).all(|x| !self.contains(x, z) || lit(x, z)) {
                break;
            }
            self.done += self.row_chunks(x0, x1, z);
            self.row += 1;
            if self.row > last {
                self.strip += 1;
                self.row = self.rows().map_or(self.row, |r| r.0);
            }
            moved = true;
        }
        moved
    }

    /// The chunks of the band's first row, which it waits for.
    pub fn first_row(&self) -> Vec<(i32, i32)> {
        let Some(&(x0, x1)) = self.strips.get(self.strip) else {
            return Vec::new();
        };
        (x0..=x1)
            .filter(|&x| self.contains(x, self.row))
            .map(|x| (x, self.row))
            .collect()
    }

    pub fn finished(&self) -> bool {
        self.strip >= self.strips.len()
    }
}

/// One parsed `/pregen` invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Start {
        radius: u32,
        shape: Shape,
        center: Option<[i32; 2]>,
    },
    Status,
    Pause,
    Continue,
    Cancel,
}

/// Parse `/pregen ...` (or `pregen ...`) the way [`command_tree`] completes
/// it. A missing center means the caller's position.
pub fn parse_command(input: &str) -> Result<Command, String> {
    let text = input.trim();
    let text = text.strip_prefix('/').unwrap_or(text);
    let mut words = text.split_whitespace();
    match words.next() {
        Some("pregen") => {}
        _ => return Err("expected `/pregen ...`".to_string()),
    }
    let Some(action) = words.next() else {
        return Err("usage: /pregen <start|status|pause|continue|cancel>".to_string());
    };
    match action {
        "start" => {
            let Some(raw_radius) = words.next() else {
                return Err("usage: /pregen start <radius> [square|circle] [<x> <z>]".to_string());
            };
            let radius = raw_radius.parse::<i64>().map_err(|_| {
                format!("radius must be an integer from 0 to {MAX_RADIUS}, got `{raw_radius}`")
            })?;
            if !(0..=i64::from(MAX_RADIUS)).contains(&radius) {
                return Err(format!(
                    "radius must be from 0 to {MAX_RADIUS}, got {radius}"
                ));
            }
            let shape = match words.next() {
                None => Shape::Square,
                Some("square") => Shape::Square,
                Some("circle") => Shape::Circle,
                Some(other) => return Err(format!("expected square or circle, got `{other}`")),
            };
            let center = match (words.next(), words.next()) {
                (None, None) => None,
                (Some(x), Some(z)) => Some([
                    x.parse::<i32>()
                        .map_err(|_| format!("center x must be an integer, got `{x}`"))?,
                    z.parse::<i32>()
                        .map_err(|_| format!("center z must be an integer, got `{z}`"))?,
                ]),
                _ => return Err("center needs both x and z".to_string()),
            };
            if let Some(extra) = words.next() {
                return Err(format!("unexpected argument `{extra}`"));
            }
            Ok(Command::Start {
                radius: radius as u32,
                shape,
                center,
            })
        }
        "status" | "pause" | "continue" | "cancel" => {
            if let Some(extra) = words.next() {
                return Err(format!("unexpected argument `{extra}`"));
            }
            Ok(match action {
                "status" => Command::Status,
                "pause" => Command::Pause,
                "continue" => Command::Continue,
                _ => Command::Cancel,
            })
        }
        other => Err(format!("unknown pregen action `{other}`")),
    }
}

/// The task lifecycle mirroring Horizon's `PregenTask`: one running task per
/// session, with pause accounting and periodic progress messages.
pub struct PregenTask {
    pub pregen: Pregen,
    pub dimension: String,
    pub paused: bool,
    /// Time spent running, up to the last pause, and when it last resumed.
    ran: Duration,
    resumed: Instant,
    reported: Instant,
    /// When the band last moved, to notice a task that stopped advancing.
    moved: Instant,
    /// The player who started it, told the progress too.
    pub owner: Option<u32>,
}

impl PregenTask {
    pub fn new(
        pregen: Pregen,
        dimension: impl Into<String>,
        owner: Option<u32>,
        now: Instant,
    ) -> Self {
        Self {
            pregen,
            dimension: dimension.into(),
            paused: false,
            ran: Duration::ZERO,
            resumed: now,
            reported: now,
            moved: now,
            owner,
        }
    }

    pub fn running_for(&self, now: Instant) -> Duration {
        if self.paused {
            self.ran
        } else {
            self.ran + now.saturating_duration_since(self.resumed)
        }
    }

    pub fn progress(&self, now: Instant) -> String {
        let p = &self.pregen;
        let seconds = self.running_for(now).as_secs_f64();
        let rate = p.done as f64 / seconds.max(1e-3);
        let left = p.total - p.done;
        let eta = if rate > 0.0 {
            duration(left as f64 / rate)
        } else {
            "unknown".into()
        };
        format!(
            "Pregenerating {}: {} of {} chunks ({:.1}%), {rate:.1} chunks/s, {} left",
            self.dimension,
            p.done,
            p.total,
            100.0 * p.done as f64 / p.total.max(1) as f64,
            if p.done == p.total {
                "nothing".into()
            } else {
                eta
            },
        )
    }

    fn pause(&mut self, now: Instant) {
        if !self.paused {
            self.ran += now.saturating_duration_since(self.resumed);
            self.paused = true;
        }
    }

    fn resume(&mut self, now: Instant) {
        if self.paused {
            self.paused = false;
            self.resumed = now;
        }
    }
}

/// `1h 02m 03s`.
fn duration(seconds: f64) -> String {
    let s = seconds.round() as u64;
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s:02}s"),
        (h, m, s) => format!("{h}h {m:02}m {s:02}s"),
    }
}

/// What the world server must provide for a pregeneration task. The Torch
/// client will call this on the local world server once its library gains
/// the pregeneration service; tests supply a fake host.
pub trait Host {
    /// Whether chunk `(x, z)` is generated, lit and post-processed.
    fn is_lit(&mut self, x: i32, z: i32) -> bool;
    /// Hold these chunks loaded (and generate/light them) now, or none.
    fn set_band(&mut self, band: Option<Band>);
    /// Optional details for a stalled first row, logged with the row.
    fn stall_report(&mut self, _row: &[(i32, i32)]) -> Option<String> {
        None
    }
}

/// The reply to one command: the message shown to the player and the
/// command's integer result, as Horizon returns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandReply {
    pub message: String,
    pub value: i32,
}

/// One progress/warning report emitted by [`PregenSession::tick`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TickMessage {
    pub owner: Option<u32>,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TickReport {
    pub messages: Vec<TickMessage>,
    pub stalled: Option<String>,
    pub finished: bool,
}

/// Holds the one running `/pregen` task and drives it each tick.
#[derive(Default)]
pub struct PregenSession {
    pub task: Option<PregenTask>,
}

impl PregenSession {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn running(&self) -> bool {
        self.task.is_some()
    }

    pub fn execute(
        &mut self,
        command: Command,
        dimension: &str,
        source: [i32; 2],
        owner: Option<u32>,
        now: Instant,
        host: &mut impl Host,
    ) -> Result<CommandReply, String> {
        match command {
            Command::Start {
                radius,
                shape,
                center,
            } => {
                if self.task.is_some() {
                    return Err(
                        "Pregeneration is already running: /pregen cancel stops it".to_string()
                    );
                }
                let [x, z] = center.unwrap_or(source);
                let pregen = Pregen::new((x >> 4, z >> 4), radius as i32 >> 4, shape);
                let total = pregen.total;
                self.task = Some(PregenTask::new(pregen, dimension, owner, now));
                Ok(CommandReply {
                    message: format!(
                        "Pregenerating {total} chunks of {dimension}: a {} of radius {radius} around {x} {z}",
                        shape.name(),
                    ),
                    value: total as i32,
                })
            }
            Command::Pause | Command::Continue => {
                let pause = matches!(command, Command::Pause);
                let Some(task) = self.task.as_mut() else {
                    return Err("No pregeneration is running".to_string());
                };
                if pause {
                    task.pause(now);
                } else {
                    task.resume(now);
                }
                let progress = task.progress(now);
                if pause {
                    host.set_band(None);
                }
                Ok(CommandReply {
                    message: format!(
                        "{}{}",
                        if pause { "Paused. " } else { "Continuing. " },
                        progress
                    ),
                    value: 1,
                })
            }
            Command::Cancel => {
                let Some(task) = self.task.take() else {
                    return Err("No pregeneration is running".to_string());
                };
                host.set_band(None);
                Ok(CommandReply {
                    message: format!("Cancelled. {}", task.progress(now)),
                    value: task.pregen.done as i32,
                })
            }
            Command::Status => {
                let Some(task) = self.task.as_ref() else {
                    return Err("No pregeneration is running".to_string());
                };
                Ok(CommandReply {
                    message: task.progress(now),
                    value: task.pregen.done as i32,
                })
            }
        }
    }

    /// Advance the band past lit rows, hand it to the host, and report
    /// progress every [`REPORT_EVERY`] (and once when it finishes). A paused
    /// task leaves the host's band alone until continued or cancelled.
    pub fn tick(&mut self, now: Instant, host: &mut impl Host) -> TickReport {
        let mut report = TickReport::default();
        let Some(task) = self.task.as_mut() else {
            return report;
        };
        if task.paused {
            return report;
        }
        if task.pregen.advance(|x, z| host.is_lit(x, z)) {
            task.moved = now;
        }
        host.set_band(task.pregen.band());
        if now.saturating_duration_since(task.moved) >= STALL {
            task.moved = now;
            let row = task.pregen.first_row();
            let detail = host
                .stall_report(&row)
                .unwrap_or_else(|| "nothing lit the row".to_string());
            report.stalled = Some(format!(
                "Torch: pregeneration waits on row {:?}: {detail}",
                row.first()
            ));
        }
        let finished = task.pregen.finished();
        if finished || now.saturating_duration_since(task.reported) >= REPORT_EVERY {
            task.reported = now;
            let owner = task.owner;
            let progress = task.progress(now);
            let text = if finished {
                format!("Done. {progress}")
            } else {
                progress
            };
            report.messages.push(TickMessage { owner, text });
            if finished {
                report.finished = true;
            }
        }
        if report.finished {
            self.task = None;
            host.set_band(None);
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    struct FakeHost {
        auto_lit: bool,
        lit: HashSet<(i32, i32)>,
        bands: Vec<Option<Band>>,
        stall: Option<String>,
    }

    impl FakeHost {
        fn new(auto_lit: bool) -> Self {
            Self {
                auto_lit,
                lit: HashSet::new(),
                bands: Vec::new(),
                stall: None,
            }
        }
    }

    impl Host for FakeHost {
        fn is_lit(&mut self, x: i32, z: i32) -> bool {
            self.auto_lit || self.lit.contains(&(x, z))
        }

        fn set_band(&mut self, band: Option<Band>) {
            self.bands.push(band);
        }

        fn stall_report(&mut self, _row: &[(i32, i32)]) -> Option<String> {
            self.stall.take()
        }
    }

    #[test]
    fn command_tree_has_all_actions_and_gamemaster_permission() {
        let tree = command_tree();
        let pregen = &tree["children"]["pregen"];
        assert_eq!(pregen["permissions"]["permission"]["level"], "gamemasters");
        let children = &pregen["children"];
        for action in ["start", "status", "pause", "continue", "cancel"] {
            assert!(children.get(action).is_some(), "{action}");
        }
        let start = &children["start"]["children"]["radius"];
        assert_eq!(start["properties"]["min"], 0);
        assert_eq!(start["properties"]["max"], 30_000_000);
        assert_eq!(
            start["children"]["square"]["children"]["center"]["parser"],
            "minecraft:vec2"
        );
    }

    #[test]
    fn parses_start_shapes_centers_and_simple_actions() {
        assert_eq!(
            parse_command("/pregen start 256").unwrap(),
            Command::Start {
                radius: 256,
                shape: Shape::Square,
                center: None
            }
        );
        assert_eq!(
            parse_command("pregen start 100 circle 16 -32").unwrap(),
            Command::Start {
                radius: 100,
                shape: Shape::Circle,
                center: Some([16, -32])
            }
        );
        assert_eq!(
            parse_command("/pregen start 0 square").unwrap(),
            Command::Start {
                radius: 0,
                shape: Shape::Square,
                center: None
            }
        );
        assert_eq!(parse_command("/pregen status").unwrap(), Command::Status);
        assert_eq!(parse_command("/pregen pause").unwrap(), Command::Pause);
        assert_eq!(
            parse_command("/pregen continue").unwrap(),
            Command::Continue
        );
        assert_eq!(parse_command("/pregen cancel").unwrap(), Command::Cancel);
    }

    #[test]
    fn rejects_bad_or_incomplete_commands() {
        assert!(parse_command("/pregen").is_err());
        assert!(parse_command("/other start 1").is_err());
        assert!(parse_command("/pregen start").is_err());
        assert!(parse_command("/pregen start -1").is_err());
        assert!(parse_command("/pregen start 30000001").is_err());
        assert!(parse_command("/pregen start 10 round").is_err());
        assert!(parse_command("/pregen start 10 circle 5").is_err());
        assert!(parse_command("/pregen start 10 5 5").is_err());
        assert!(parse_command("/pregen status extra").is_err());
        assert!(parse_command("/pregen jump").is_err());
        assert_eq!(
            parse_command("/pregen start 30000000").unwrap(),
            Command::Start {
                radius: 30_000_000,
                shape: Shape::Square,
                center: None
            }
        );
    }

    #[test]
    fn duration_formats_seconds_minutes_and_hours() {
        assert_eq!(duration(5.0), "5s");
        assert_eq!(duration(62.0), "1m 02s");
        assert_eq!(duration(3723.0), "1h 02m 03s");
    }

    #[test]
    fn sweeps_every_chunk_of_the_area_once() {
        for shape in [Shape::Square, Shape::Circle] {
            for (center, radius) in [((0, 0), 0), ((3, -7), 5), ((-40, 12), 17), ((0, 0), 60)] {
                let mut p = Pregen::new(center, radius, shape);
                let r = i64::from(radius);
                let area = (-radius..=radius)
                    .flat_map(|dz| (-radius..=radius).map(move |dx| (dx, dz)))
                    .filter(|&(dx, dz)| {
                        shape == Shape::Square
                            || i64::from(dx).pow(2) + i64::from(dz).pow(2) <= r * r
                    })
                    .count() as u64;
                assert_eq!(p.total, area, "{shape:?} {radius}");
                let mut seen = HashSet::new();
                while !p.finished() {
                    let band = p.band().unwrap();
                    assert!(band.z0 <= band.z1);
                    let row = p.first_row();
                    for &(x, z) in &row {
                        assert!(seen.insert((x, z)), "{x} {z} twice");
                    }
                    assert!(
                        p.advance(|x, z| z == band.z0 && row.contains(&(x, z))) || row.is_empty()
                    );
                }
                assert_eq!(
                    (p.done, seen.len() as u64),
                    (area, area),
                    "{shape:?} {radius}"
                );
            }
        }
    }

    #[test]
    fn a_huge_area_is_planned_at_once() {
        let started = Instant::now();
        let p = Pregen::new((0, 0), 30_000_000 >> 4, Shape::Circle);
        assert!(p.total > 11_000_000_000_000);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_session_reports_done_and_leaves_no_band() {
        let t0 = Instant::now();
        let mut session = PregenSession::new();
        let mut host = FakeHost::new(true);
        let reply = session
            .execute(
                Command::Start {
                    radius: 32,
                    shape: Shape::Square,
                    center: Some([0, 0]),
                },
                "minecraft:overworld",
                [100, 100],
                Some(7),
                t0,
                &mut host,
            )
            .unwrap();
        assert!(reply.message.contains("25 chunks"));
        assert_eq!(reply.value, 25);
        assert!(session.running());
        let report = session.tick(t0, &mut host);
        assert!(report.finished);
        assert_eq!(report.messages.len(), 1);
        assert_eq!(report.messages[0].owner, Some(7));
        assert!(report.messages[0].text.starts_with("Done. Pregenerating"));
        assert!(report.messages[0].text.contains("25 of 25 chunks"));
        assert!(report.messages[0].text.contains("nothing left"));
        assert!(!session.running());
        assert_eq!(host.bands.last(), Some(&None));
    }

    #[test]
    fn duplicate_start_and_commands_without_a_task_fail() {
        let t0 = Instant::now();
        let mut session = PregenSession::new();
        let mut host = FakeHost::new(false);
        for command in [
            Command::Status,
            Command::Pause,
            Command::Continue,
            Command::Cancel,
        ] {
            let err = session
                .execute(command, "dim", [0, 0], None, t0, &mut host)
                .unwrap_err();
            assert_eq!(err, "No pregeneration is running");
        }
        let start = Command::Start {
            radius: 16,
            shape: Shape::Square,
            center: None,
        };
        session
            .execute(start, "dim", [10, 20], None, t0, &mut host)
            .unwrap();
        assert_eq!(
            session
                .execute(start, "dim", [10, 20], None, t0, &mut host)
                .unwrap_err(),
            "Pregeneration is already running: /pregen cancel stops it"
        );
    }

    #[test]
    fn progress_reports_rate_and_eta() {
        let t0 = Instant::now();
        let mut session = PregenSession::new();
        let mut host = FakeHost::new(false);
        session
            .execute(
                Command::Start {
                    radius: 64,
                    shape: Shape::Square,
                    center: Some([0, 0]),
                },
                "minecraft:overworld",
                [0, 0],
                None,
                t0,
                &mut host,
            )
            .unwrap();
        let task = session.task.as_mut().unwrap();
        assert_eq!(task.pregen.total, 81);
        task.pregen.done = 10;
        let text = task.progress(t0 + Duration::from_secs(10));
        assert_eq!(
            text,
            "Pregenerating minecraft:overworld: 10 of 81 chunks (12.3%), 1.0 chunks/s, 1m 11s left"
        );
    }

    #[test]
    fn pause_freezes_running_time_and_releases_the_band() {
        let t0 = Instant::now();
        let mut session = PregenSession::new();
        let mut host = FakeHost::new(false);
        session
            .execute(
                Command::Start {
                    radius: 15,
                    shape: Shape::Square,
                    center: Some([0, 0]),
                },
                "dim",
                [0, 0],
                None,
                t0,
                &mut host,
            )
            .unwrap();
        let paused = session
            .execute(
                Command::Pause,
                "dim",
                [0, 0],
                None,
                t0 + Duration::from_secs(5),
                &mut host,
            )
            .unwrap();
        assert!(
            paused
                .message
                .starts_with("Paused. Pregenerating dim: 0 of 1")
        );
        assert_eq!(host.bands.last(), Some(&None));
        let before = session
            .task
            .as_ref()
            .unwrap()
            .running_for(t0 + Duration::from_secs(20));
        assert_eq!(before, Duration::from_secs(5));
        let report = session.tick(t0 + Duration::from_secs(20), &mut host);
        assert!(report.messages.is_empty());
        let continued = session
            .execute(
                Command::Continue,
                "dim",
                [0, 0],
                None,
                t0 + Duration::from_secs(20),
                &mut host,
            )
            .unwrap();
        assert!(
            continued
                .message
                .starts_with("Continuing. Pregenerating dim:")
        );
        let after = session
            .task
            .as_ref()
            .unwrap()
            .running_for(t0 + Duration::from_secs(25));
        assert_eq!(after, Duration::from_secs(10));
    }

    #[test]
    fn cancel_returns_done_count_and_clears_task() {
        let t0 = Instant::now();
        let mut session = PregenSession::new();
        let mut host = FakeHost::new(false);
        session
            .execute(
                Command::Start {
                    radius: 15,
                    shape: Shape::Square,
                    center: None,
                },
                "dim",
                [0, 0],
                None,
                t0,
                &mut host,
            )
            .unwrap();
        session.task.as_mut().unwrap().pregen.done = 1;
        let reply = session
            .execute(
                Command::Cancel,
                "dim",
                [0, 0],
                None,
                t0 + Duration::from_secs(2),
                &mut host,
            )
            .unwrap();
        assert_eq!(reply.value, 1);
        assert!(
            reply
                .message
                .starts_with("Cancelled. Pregenerating dim: 1 of 1")
        );
        assert!(!session.running());
        assert_eq!(host.bands.last(), Some(&None));
    }

    #[test]
    fn tick_reports_periodically_and_warns_when_stalled() {
        let t0 = Instant::now();
        let mut session = PregenSession::new();
        let mut host = FakeHost::new(false);
        host.stall = Some("2 not loaded, 1 being lit".to_string());
        session
            .execute(
                Command::Start {
                    radius: 32,
                    shape: Shape::Square,
                    center: Some([0, 0]),
                },
                "dim",
                [0, 0],
                Some(3),
                t0,
                &mut host,
            )
            .unwrap();
        let quiet = session.tick(t0 + Duration::from_secs(1), &mut host);
        assert!(quiet.messages.is_empty());
        assert!(quiet.stalled.is_none());
        assert_eq!(
            host.bands.last().and_then(|b| *b).map(|b| (b.x0, b.x1)),
            Some((-2, 2))
        );
        let periodic = session.tick(t0 + Duration::from_secs(5), &mut host);
        assert_eq!(periodic.messages.len(), 1);
        assert!(
            periodic.messages[0]
                .text
                .starts_with("Pregenerating dim: 0 of 25")
        );
        let stalled = session.tick(t0 + Duration::from_secs(31), &mut host);
        assert_eq!(
            stalled.stalled.as_deref(),
            Some("Torch: pregeneration waits on row Some((-2, -2)): 2 not loaded, 1 being lit")
        );
        assert!(!stalled.finished);
    }

    #[test]
    fn enabling_accepts_either_the_option_or_the_launch_flag() {
        assert!(enabled(true));
    }
}
