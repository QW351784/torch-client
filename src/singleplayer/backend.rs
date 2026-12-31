use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::platform::time::Instant;

use super::library::{self, World};
use super::store;

const SIMULATION_DISTANCE: u32 = 12;
const MIN_VIEW_DISTANCE: u32 = 2;
#[cfg(not(target_arch = "wasm32"))]
const EXIT_WAIT: Duration = Duration::from_secs(30);
#[cfg(not(target_arch = "wasm32"))]
const EXIT_POLL: Duration = Duration::from_millis(50);

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Phase {
    Starting,
    Generating { done: u32, total: u32 },
    Joining,
    Playing,
    Saving,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stage {
    Starting,
    Generating { done: u32, total: u32 },
    Joining,
    Playing,
    Saving,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct LanStatus {
    pub port: Option<u16>,
    pub guest_commands: bool,
    pub force_game_mode: bool,
}

impl LanStatus {
    pub(super) const CLOSED: LanStatus = LanStatus {
        port: None,
        guest_commands: false,
        force_game_mode: true,
    };
}

struct Local {
    name: String,
    world: Arc<World>,
    _lock: store::SessionLock,
    stage: Stage,
    paused: bool,
    failure: Option<String>,
    timing: Timing,
    last_save: Instant,
    game_mode: store::GameMode,
    allow_commands: bool,
    split_started: bool,
    #[cfg(seed_lod)]
    seed: Option<i64>,
}

struct Timing {
    opened: Instant,
    generating: Option<Instant>,
    ready: Option<Instant>,
    saving: Option<Instant>,
}

impl Timing {
    fn new() -> Self {
        Timing {
            opened: Instant::now(),
            generating: None,
            ready: None,
            saving: None,
        }
    }
}

fn ms(d: Duration) -> u128 {
    d.as_millis()
}

static LOCAL: Mutex<Option<Local>> = Mutex::new(None);

pub(crate) fn open(folder: &str, view_distance: u32) -> Result<(), String> {
    let mut slot = LOCAL.lock().unwrap();
    if slot.is_some() {
        // en: Another world is still open or saving.
        return Err(crate::lang::tr!("singleplayer.busy").to_owned());
    }
    let lock = store::SessionLock::take(folder)?;
    let mut summary = store::read(folder)?;
    summary.last_played = crate::platform::time::unix_ms();
    summary.version = crate::ASSET_VERSION.to_string();
    let data = data(true)?;
    let config = config(&summary, view_distance, &data);
    summary.rules_applied = true;
    store::save(&summary)?;
    #[cfg(not(target_arch = "wasm32"))]
    let world = World::start(&config)?;
    #[cfg(target_arch = "wasm32")]
    let world = World::start(&config, data.packed)?;
    crate::log_info!("worlds", "opening {folder}");
    let game_mode = summary.settings.game_mode;
    let allow_commands = summary.settings.effective_allow_commands();
    #[cfg(seed_lod)]
    let seed = (summary.settings.world_type == "minecraft:normal")
        .then(|| store::parse_seed(&summary.settings.seed))
        .flatten();
    *slot = Some(Local {
        name: summary.settings.name,
        world: Arc::new(world),
        _lock: lock,
        stage: Stage::Starting,
        paused: false,
        failure: None,
        timing: Timing::new(),
        last_save: Instant::now(),
        game_mode,
        allow_commands,
        split_started: false,
        #[cfg(seed_lod)]
        seed,
    });
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn world_threads() -> Option<usize> {
    if cfg!(target_os = "android") {
        Some(2)
    } else {
        None
    }
}

#[cfg(target_arch = "wasm32")]
fn world_threads() -> Option<usize> {
    let cores = web_sys::window().map_or(0.0, |w| w.navigator().hardware_concurrency());
    Some(((cores as usize) / 2).clamp(2, 4))
}

#[cfg(not(target_arch = "wasm32"))]
fn save_path(folder: &str) -> String {
    let dir = store::world_dir(folder);
    std::path::absolute(&dir)
        .unwrap_or(dir)
        .to_string_lossy()
        .into_owned()
}

#[cfg(target_arch = "wasm32")]
fn save_path(folder: &str) -> String {
    format!("/saves/{folder}")
}

pub(super) fn data(structures: bool) -> Result<super::worldgen_data::Folders, String> {
    super::worldgen_data::ensure(structures).map_err(|e| match e {
        super::worldgen_data::Error::Missing(dir) => {
            crate::log_error!("worlds", "no {dir} in the game files");
            // en: The game files have no world generation data. Clear the cached assets in Options so they are downloaded again.
            crate::lang::tr!("singleplayer.worldgen.missing").to_owned()
        }
        super::worldgen_data::Error::Io(detail) => {
            crate::log_error!("worlds", "could not prepare the worldgen data: {detail}");
            // en: Could not prepare the world generation data: %s
            crate::lang::trf!("singleplayer.worldgen.failed", detail)
        }
    })
}

fn config(
    summary: &store::WorldSummary,
    view_distance: u32,
    data: &super::worldgen_data::Folders,
) -> String {
    let s = &summary.settings;
    let view = view_distance.max(MIN_VIEW_DISTANCE);
    let rules: serde_json::Map<String, serde_json::Value> = s
        .game_rules
        .iter()
        .filter(|_| !summary.rules_applied)
        .map(|(k, v)| {
            let value = match v.as_str() {
                "true" => serde_json::Value::Bool(true),
                "false" => serde_json::Value::Bool(false),
                text => text
                    .parse::<i64>()
                    .map_or_else(|_| serde_json::Value::String(text.to_owned()), Into::into),
            };
            (k.clone(), value)
        })
        .collect();
    let mut config = serde_json::json!({
        "save_path": save_path(&summary.folder),
        "worldgen_data": data.worldgen.to_string_lossy(),
        "structure_data": data.structure.to_string_lossy(),
        "level_name": s.name,
        "seed": s.seed,
        "game_mode": s.game_mode.key(),
        "difficulty": s.effective_difficulty().key(),
        "allow_commands": s.effective_allow_commands(),
        "world_type": s.world_type,
        "game_rules": rules,
        "view_distance": view,
        "simulation_distance": SIMULATION_DISTANCE.min(view),
        "player_name": crate::client::bot::username(),
        "threads": world_threads(),
    });
    if let (Some(config), Some(features)) = (config.as_object_mut(), feature_config().as_object()) {
        config.extend(features.clone());
    }
    config.to_string()
}

pub(crate) fn is_local() -> bool {
    LOCAL.lock().unwrap().is_some()
}

#[cfg(seed_lod)]
pub(crate) fn local_seed() -> Option<i64> {
    LOCAL.lock().unwrap().as_ref().and_then(|l| l.seed)
}

pub(crate) fn host_settings() -> Option<(store::GameMode, bool)> {
    LOCAL
        .lock()
        .unwrap()
        .as_ref()
        .map(|l| (l.game_mode, l.allow_commands))
}

pub(crate) fn lan_status() -> LanStatus {
    LOCAL
        .lock()
        .unwrap()
        .as_ref()
        .map_or(LanStatus::CLOSED, |l| l.world.lan_status())
}

pub(crate) fn lan_open(port: u16) -> Option<u16> {
    let slot = LOCAL.lock().unwrap();
    match slot.as_ref()?.world.lan_open(port) {
        Ok(bound) => {
            crate::log_info!("worlds", "opened the world to LAN on port {bound}");
            Some(bound)
        }
        Err(code) => {
            crate::log_warn!(
                "worlds",
                "could not open the world to LAN on port {port}: code {code}"
            );
            None
        }
    }
}

pub(crate) fn lan_close() -> bool {
    let slot = LOCAL.lock().unwrap();
    let Some(local) = slot
        .as_ref()
        .filter(|l| l.world.lan_status().port.is_some())
    else {
        return false;
    };
    local.world.lan_close();
    crate::log_info!("worlds", "closed the world to LAN");
    true
}

pub(crate) fn lan_set(guest_commands: bool, force_game_mode: bool) {
    if let Some(local) = LOCAL.lock().unwrap().as_ref() {
        local.world.lan_set(guest_commands, force_game_mode);
    }
}

/// Start the local multiplayer host: open LAN, tile the primary window and spawn one child
/// Torch process per extra player (offline username `PlayerN`, connected to 127.0.0.1:<port>
/// with the child window's geometry in `TORCH_WINDOW_GEOMETRY`). Desktop only.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn start_split(world: &World, players: usize, allow_commands: bool) {
    stop_split_children();
    let players = players.clamp(2, crate::splitscreen::MAX_PLAYERS);
    world.lan_set(allow_commands, false);
    let port = match world.lan_open(0) {
        Ok(port) => port,
        Err(code) => {
            crate::log_warn!("worlds", "split screen: could not open LAN (code {code})");
            return;
        }
    };
    let base = crate::splitscreen::window_rect().unwrap_or([0, 0, 1280, 720]);
    let (two, three) = crate::splitscreen::shapes();
    let rects = crate::splitscreen::tile_rects(players, base, two, three);
    if let Some(first) = rects.first() {
        crate::splitscreen::request_window(*first);
    }
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            crate::log_warn!("worlds", "split screen: cannot find own executable: {e}");
            return;
        }
    };
    let host_name = crate::client::bot::username();
    let mut children = Vec::new();
    for (index, rect) in rects.iter().enumerate().skip(1) {
        let mut name = format!("Player{}", index + 1);
        if name.eq_ignore_ascii_case(&host_name) {
            name = format!("Guest{}", index + 1);
        }
        let geometry = format!("{},{},{},{}", rect[0], rect[1], rect[2], rect[3]);
        let mut command = std::process::Command::new(&exe);
        command
            .arg("-u")
            .arg(&name)
            .arg("-a")
            .arg(format!("127.0.0.1:{port}"))
            .env("TORCH_WINDOW_GEOMETRY", geometry)
            .env_remove("TORCH_SPLIT")
            .env_remove("HORIZON_SPLIT");
        match command.spawn() {
            Ok(child) => {
                crate::log_info!("worlds", "split screen: started {name} on LAN port {port}");
                children.push(child);
            }
            Err(e) => crate::log_warn!("worlds", "split screen: could not start {name}: {e}"),
        }
    }
    if let Ok(mut slot) = SPLIT_CHILDREN.lock() {
        *slot = children;
    }
    crate::log_info!("worlds", "split screen: {players} players across tiled windows on port {port}");
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
static SPLIT_CHILDREN: Mutex<Vec<std::process::Child>> = Mutex::new(Vec::new());

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn stop_split_children() {
    let Ok(mut slot) = SPLIT_CHILDREN.lock() else { return };
    for child in slot.drain(..) {
        let mut child = child;
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn start_split(_world: &World, _players: usize, _allow_commands: bool) {}

#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn stop_split_children() {}

/// Apply the Open-to-LAN screen settings: configure permissions and (re)open the listener.
pub(crate) fn apply_lan(port: u16, guest_commands: bool) -> Result<u16, String> {
    lan_set(guest_commands, false);
    if lan_status().port.is_some() {
        lan_close();
    }
    lan_open(port).ok_or_else(|| format!("LAN port {port} unavailable"))
}

/// Stop listening for LAN guests.
pub(crate) fn close_lan() {
    lan_close();
}

enum Then {
    Nothing,
    Join(Arc<World>, String),
    Failed { connected: bool, world: Box<Local> },
}

pub(crate) fn phase() -> Option<Phase> {
    let slot_taken = crate::client::bot::busy();
    let (phase, then) = {
        let mut slot = LOCAL.lock().unwrap();
        let local = slot.as_mut()?;
        let status = local.world.poll();
        match status.map(|s| s.state) {
            Some(library::TW_STOPPED) => {
                if let Some(at) = local.timing.saving {
                    crate::log_info!(
                        "worlds",
                        "timing: saved and stopped in {} ms",
                        ms(at.elapsed())
                    );
                }
                let failure = slot.take().and_then(|mut l| l.failure.take());
                crate::log_info!("worlds", "the world has stopped");
                return failure.map(Phase::Failed);
            }
            Some(library::TW_FAILED) | None => {
                let error = local.world.error();
                crate::log_error!("worlds", "the world failed: {error}");
                let reason = local.failure.take().unwrap_or(error);
                let reason = if reason.is_empty() {
                    // en: The singleplayer world stopped with an error.
                    crate::lang::tr!("singleplayer.failed").to_owned()
                } else {
                    reason
                };
                let connected = matches!(local.stage, Stage::Joining | Stage::Playing);
                let world = Box::new(slot.take()?);
                (Phase::Failed(reason), Then::Failed { connected, world })
            }
            Some(state) => {
                let status = status.unwrap_or_default();
                let mut then = Then::Nothing;
                let timing = &mut local.timing;
                if local.stage == Stage::Saving && timing.saving.is_none() {
                    timing.saving = Some(Instant::now());
                }
                match (local.stage, state) {
                    (Stage::Saving, _) => {}
                    (_, library::TW_STOPPING) => local.stage = Stage::Saving,
                    (Stage::Starting | Stage::Generating { .. }, library::TW_STARTING) => {
                        local.stage = Stage::Starting;
                    }
                    (Stage::Starting | Stage::Generating { .. }, library::TW_GENERATING) => {
                        if timing.generating.is_none() {
                            let now = Instant::now();
                            crate::log_info!(
                                "worlds",
                                "timing: server started and world loaded in {} ms",
                                ms(now - timing.opened)
                            );
                            timing.generating = Some(now);
                        }
                        local.stage = Stage::Generating {
                            done: status.chunks_done,
                            total: status.chunks_total,
                        };
                    }
                    (Stage::Starting | Stage::Generating { .. }, library::TW_READY)
                        if slot_taken => {}
                    (Stage::Starting | Stage::Generating { .. }, library::TW_READY) => {
                        let now = Instant::now();
                        let since = timing.generating.unwrap_or(timing.opened);
                        let secs = (now - since).as_secs_f64();
                        let total = status.chunks_total;
                        let rate = if secs > 0.0 {
                            f64::from(total) / secs
                        } else {
                            0.0
                        };
                        crate::log_info!(
                            "worlds",
                            "timing: spawn area ready, {total} chunks in {secs:.2} s ({rate:.1} chunks/s)"
                        );
                        timing.ready = Some(now);
                        local.stage = Stage::Joining;
                        if !local.split_started {
                            local.split_started = true;
                            let players = crate::splitscreen::requested_players();
                            if players >= 2 {
                                start_split(&local.world, players, local.allow_commands);
                            }
                        }
                        then = Then::Join(Arc::clone(&local.world), local.name.clone());
                    }
                    _ => {}
                }
                (phase_of(local.stage), then)
            }
        }
    };
    match then {
        Then::Nothing => {}
        Then::Join(world, name) => {
            if let Err(reason) = join(world, name) {
                fail(reason);
                return Some(Phase::Saving);
            }
        }
        Then::Failed { connected, world } => {
            stop_split_children();
            crate::client::parked::discard();
            if connected {
                leave_bot();
            }
            drop(world);
        }
    }
    if phase == Phase::Joining && in_world() {
        let mut slot = LOCAL.lock().unwrap();
        if let Some(local) = slot.as_mut().filter(|l| l.stage == Stage::Joining) {
            let t = &local.timing;
            let joined = t.ready.map_or(0, |at| ms(at.elapsed()));
            crate::log_info!(
                "worlds",
                "timing: joined in {joined} ms; {:.2} s from Play to in world",
                t.opened.elapsed().as_secs_f64()
            );
            local.stage = Stage::Playing;
            return Some(Phase::Playing);
        }
    }
    Some(phase)
}

fn phase_of(stage: Stage) -> Phase {
    match stage {
        Stage::Starting => Phase::Starting,
        Stage::Generating { done, total } => Phase::Generating { done, total },
        Stage::Joining => Phase::Joining,
        Stage::Playing => Phase::Playing,
        Stage::Saving => Phase::Saving,
    }
}

fn join(world: Arc<World>, name: String) -> Result<(), String> {
    let connection =
        super::pipe::connect(world).inspect_err(|e| crate::log_error!("worlds", "{e}"))?;
    crate::client::parked::park(connection);
    crate::client::bot::start_local(name).inspect_err(|_| crate::client::parked::discard())
}

fn fail(reason: String) {
    crate::log_warn!("worlds", "stopping the world: {reason}");
    stop_split_children();
    let mut slot = LOCAL.lock().unwrap();
    if let Some(local) = slot.as_mut() {
        local.failure = Some(reason);
        local.stage = Stage::Saving;
        local.world.stop();
    }
}

fn in_world() -> bool {
    crate::SHARED
        .get()
        .is_some_and(|s| s.lock().unwrap().in_world)
}

fn leave_bot() {
    let live = crate::SHARED
        .get()
        .is_some_and(|s| !s.lock().unwrap().session_ended);
    if live {
        crate::client::bot::request_disconnect();
    }
}

const SAVE_ON_PAUSE_AFTER: Duration = Duration::from_secs(60);

pub(crate) fn set_paused(paused: bool) {
    let mut slot = LOCAL.lock().unwrap();
    let Some(local) = slot.as_mut() else { return };
    let paused = paused && local.stage == Stage::Playing && local.world.lan_status().port.is_none();
    if local.paused != paused {
        if paused && local.last_save.elapsed() >= SAVE_ON_PAUSE_AFTER {
            crate::log_info!("worlds", "saving on pause");
            local.world.save();
            local.last_save = Instant::now();
        }
        local.world.set_paused(paused);
        local.paused = paused;
    }
}

pub(crate) fn save_and_quit() {
    stop_split_children();
    let connected = {
        let mut slot = LOCAL.lock().unwrap();
        let Some(local) = slot.as_mut() else { return };
        if local.stage == Stage::Saving {
            return;
        }
        let connected = matches!(local.stage, Stage::Joining | Stage::Playing);
        crate::log_info!("worlds", "saving and leaving the world");
        local.stage = Stage::Saving;
        if local.paused {
            local.world.set_paused(false);
            local.paused = false;
        }
        local.world.stop();
        connected
    };
    crate::client::parked::discard();
    if connected {
        leave_bot();
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn shutdown() {
    stop_split_children();
    let Some(local) = LOCAL.lock().unwrap().take() else {
        return;
    };
    if local.stage != Stage::Saving {
        local.world.stop();
    }
    let deadline = Instant::now() + EXIT_WAIT;
    loop {
        match local.world.poll().map(|s| s.state) {
            Some(library::TW_STOPPED | library::TW_FAILED) | None => break,
            Some(_) if Instant::now() >= deadline => {
                crate::log_error!(
                    "worlds",
                    "the world did not stop within {} seconds",
                    EXIT_WAIT.as_secs()
                );
                break;
            }
            Some(_) => std::thread::sleep(EXIT_POLL),
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn shutdown() {
    let mut slot = LOCAL.lock().unwrap();
    let Some(local) = slot.as_mut() else { return };
    if local.stage != Stage::Saving {
        local.stage = Stage::Saving;
        local.world.stop();
    }
}

/// Options handed to the local world server's startup JSON. A library that doesn't know them
/// ignores the extra fields; one that adds the services can enable them from here.
fn feature_config() -> serde_json::Value {
    feature_config_for(
        crate::pregen::requested(),
        crate::legacy_combat::active().legacy,
    )
}

fn feature_config_for(pregen: bool, legacy_combat: bool) -> serde_json::Value {
    serde_json::json!({
        "pregen": pregen,
        "combat_rules": { "legacy": legacy_combat },
    })
}

#[cfg(test)]
mod tests {
    use super::feature_config_for;

    #[test]
    fn pregen_and_combat_rules_follow_local_world_options() {
        let on = feature_config_for(true, true);
        assert_eq!(on["pregen"], true);
        assert_eq!(on["combat_rules"]["legacy"], true);
        let off = feature_config_for(false, false);
        assert_eq!(off["pregen"], false);
        assert_eq!(off["combat_rules"]["legacy"], false);
    }
}
