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
        return Err(crate::lang::tr!("singleplayer.busy").to_owned());
    }
    let lock = store::SessionLock::take(folder)?;
    let mut summary = store::read(folder)?;
    summary.last_played = crate::platform::time::unix_ms();
    summary.version = crate::ASSET_VERSION.to_string();
    let data = data()?;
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

pub(super) fn data() -> Result<super::worldgen_data::Folders, String> {
    super::worldgen_data::ensure().map_err(|e| match e {
        super::worldgen_data::Error::Missing(dir) => {
            crate::log_error!("worlds", "no {dir} in the game files");
            crate::lang::tr!("singleplayer.worldgen.missing").to_owned()
        }
        super::worldgen_data::Error::Io(detail) => {
            crate::log_error!("worlds", "could not prepare the worldgen data: {detail}");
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
