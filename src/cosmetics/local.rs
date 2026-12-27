//! Cosmetic items in a folder instead of Horizon's service
//! (`HORIZON_COSMETICS_LOCAL`, or Torch's `TORCH_COSMETICS_LOCAL`): every
//! player wears the first item file of each slot, by file name. This mirrors
//! Horizon's local transport without any network or account dependency.

use crate::cosmetics::{Item, Slot};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A folder of item JSON files.
#[derive(Clone, Debug)]
pub struct Local {
    dir: PathBuf,
}

impl Local {
    pub fn new(dir: impl AsRef<Path>) -> Self {
        Self {
            dir: dir.as_ref().to_path_buf(),
        }
    }

    /// Every readable item in the folder, sorted by file name; files whose
    /// stem is not the item's id are ignored, as Horizon does.
    pub fn items(&self) -> Vec<Arc<Item>> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        files.sort();
        files
            .into_iter()
            .filter_map(|file| {
                let item = Item::parse(&std::fs::read(&file).ok()?).ok()?;
                let stem = file.file_stem()?;
                (*stem == *item.id).then(|| Arc::new(item))
            })
            .collect()
    }

    /// The first item of each wearable slot, by file name; emotes are not worn.
    pub fn worn(&self) -> Arc<[Arc<Item>]> {
        let mut slots = Vec::new();
        let mut worn = Vec::new();
        for item in self.items() {
            if item.slot != Slot::Emote && !slots.contains(&item.slot) {
                slots.push(item.slot);
                worn.push(item);
            }
        }
        worn.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

    fn item(id: &str, slot: &str) -> String {
        format!(
            r#"{{"format":1,"id":"{id}","slot":"{slot}","texture":{{"png":"{PNG}"}},"parts":[]}}"#
        )
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "torch-cosmetics-local-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn picks_first_file_of_each_slot_and_skips_emotes_and_mismatched_names() {
        let dir = temp_dir("slots");
        std::fs::write(dir.join("b_hat.json"), item("b_hat", "head")).unwrap();
        std::fs::write(dir.join("a_hat.json"), item("a_hat", "head")).unwrap();
        std::fs::write(dir.join("cape.json"), item("cape", "back")).unwrap();
        std::fs::write(
            dir.join("wave.json"),
            r#"{"format":1,"id":"wave","slot":"emote","parts":[],"emote":{"length":4,"blend":0,"tracks":[{"part":"head","keys":[{"t":0},{"t":4}]}]}}"#,
        )
        .unwrap();
        // File stem differs from the item id: ignored.
        std::fs::write(dir.join("renamed.json"), item("other", "shoulder")).unwrap();
        std::fs::write(dir.join("broken.json"), "{not json").unwrap();
        let worn = Local::new(&dir).worn();
        let ids: Vec<&str> = worn.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["a_hat", "cape"]);
        assert_eq!(Local::new(&dir).items().len(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_folder_is_empty_not_panicking() {
        let local = Local::new("/nonexistent/torch-cosmetics-folder");
        assert!(local.items().is_empty());
        assert!(local.worn().is_empty());
    }
}