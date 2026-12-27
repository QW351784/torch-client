//! Instance-local splitscreen profiles: valid names, hidden entries and the cached first player
//! name. Ported from Horizon `split_profiles.rs`/`store.rs`; no account or server login is done
//! here.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

pub const NAME_MAX: usize = 16;
const HIDDEN: &str = ".hidden";

/// A player name a server takes, and so a profile's folder name: 3 to 16 letters, digits or
/// underscores.
pub fn valid_name(name: &str) -> bool {
    (3..=NAME_MAX).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The first player's name for every open profile page, whose offline file is read once a second.
#[derive(Default)]
pub struct FirstPlayer(Option<(Instant, String)>);

impl FirstPlayer {
    const READ_AGAIN: Duration = Duration::from_secs(1);

    pub fn get(&mut self, now: Instant, read: impl FnOnce() -> String) -> String {
        match &self.0 {
            Some((at, name)) if now.saturating_duration_since(*at) < Self::READ_AGAIN => {
                name.clone()
            }
            _ => self.0.insert((now, read())).1.clone(),
        }
    }
}

/// Profile folder names under `root`, sorted case-insensitively, skipping hidden entries.
pub fn names(root: &Path) -> io::Result<Vec<String>> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if entry.file_type()?.is_dir() && valid_name(&name) && !entry.path().join(HIDDEN).exists() {
            names.push(name);
        }
    }
    names.sort_by_key(|n| n.to_lowercase());
    Ok(names)
}

fn valid(name: &str) -> io::Result<()> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid offline profile name",
        ))
    }
}

/// Hide a profile from the picker without removing its settings or world saves.
pub fn hide(root: &Path, name: &str) -> io::Result<()> {
    valid(name)?;
    std::fs::write(root.join(name).join(HIDDEN), b"")
}

/// Restore the exact name: case changes would select another offline UUID.
pub fn restore(root: &Path, name: &str) -> io::Result<()> {
    valid(name)?;
    std::fs::create_dir_all(root)?;
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let old = entry.file_name();
        let Some(old) = old.to_str() else { continue };
        if entry.file_type()?.is_dir() && old != name && old.eq_ignore_ascii_case(name) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("Use the existing spelling: {old}"),
            ));
        }
    }
    std::fs::create_dir_all(root.join(name))?;
    match std::fs::remove_file(root.join(name).join(HIDDEN)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_profile_names_are_three_to_sixteen_word_characters() {
        assert!(valid_name("jordank"));
        assert!(valid_name("abc"));
        assert!(!valid_name("ab"));
        assert!(!valid_name("abcdefghijklmnopq"));
        assert!(!valid_name("../bad"));
        assert!(!valid_name("bad-name"));
    }

    #[test]
    fn first_player_name_is_cached_for_one_second() {
        let t0 = Instant::now();
        let mut cache = FirstPlayer::default();
        let mut reads = 0;
        assert_eq!(
            cache.get(t0, || {
                reads += 1;
                "P1".into()
            }),
            "P1"
        );
        assert_eq!(
            cache.get(t0 + Duration::from_millis(500), || {
                reads += 1;
                "P2".into()
            }),
            "P1"
        );
        assert_eq!(
            cache.get(t0 + Duration::from_secs(1), || {
                reads += 1;
                "P2".into()
            }),
            "P2"
        );
        assert_eq!(reads, 2);
    }

    #[test]
    fn hide_and_restore_preserve_settings_and_stay_in_one_instance() {
        let root = std::env::temp_dir().join(format!("torch-profile-store-{}", std::process::id()));
        let (_a, b) = (root.join("a"), root.join("b"));
        let a = root.join("a");
        restore(&a, "jordank").unwrap();
        let options = a.join("jordank/options.txt");
        std::fs::write(&options, "guiScale:2\n").unwrap();
        assert_eq!(names(&a).unwrap(), ["jordank"]);
        assert!(names(&b).unwrap().is_empty());
        hide(&a, "jordank").unwrap();
        assert!(names(&a).unwrap().is_empty());
        assert!(restore(&a, "JordanK").is_err());
        restore(&a, "jordank").unwrap();
        assert_eq!(std::fs::read_to_string(options).unwrap(), "guiScale:2\n");
        assert_eq!(names(&a).unwrap(), ["jordank"]);
        assert!(hide(&a, "../bad").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
