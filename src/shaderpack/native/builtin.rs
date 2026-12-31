use std::path::Path;

use crate::util::pack::Source;

pub(crate) const TORCH_VIBRANT: &str = "Torch Vibrant";
pub(crate) const CLEAR_VIEW: &str = "Clear View";

/// In the order they are offered on the Shader Packs page.
pub(crate) const NAMES: &[&str] = &[TORCH_VIBRANT, CLEAR_VIEW];

macro_rules! files {
    ($folder:literal; $($path:literal),* $(,)?) => {
        &[$(
            (concat!("/", $path), include_bytes!(concat!("builtin/", $folder, "/", $path)) as &[u8]),
        )*]
    };
}

struct Builtin {
    name: &'static str,
    files: &'static [(&'static str, &'static [u8])],
}

const TORCH_VIBRANT_FILES: &[(&str, &[u8])] = files!["torch_vibrant";
    "pack.toml",
    "lang/en_us.toml",
    "bloom.wgsl",
    "opaque.wgsl",
    "present.wgsl",
    "translucent.wgsl",
    "lib/common.wgsl",
    "lib/daylight.wgsl",
    "lib/grade.wgsl",
    "lib/options.wgsl",
    "lib/shading.wgsl",
    "lib/shadow.wgsl",
    "lib/sky.wgsl",
    "lib/world.wgsl",
];

const CLEAR_VIEW_FILES: &[(&str, &[u8])] = files!["clear_view";
    "pack.toml",
    "lang/en_us.toml",
    "bloom.wgsl",
    "opaque.wgsl",
    "present.wgsl",
    "translucent.wgsl",
    "lib/common.wgsl",
    "lib/daylight.wgsl",
    "lib/grade.wgsl",
    "lib/options.wgsl",
    "lib/shading.wgsl",
    "lib/shadow.wgsl",
    "lib/sky.wgsl",
    "lib/world.wgsl",
];

const PACKS: &[Builtin] = &[
    Builtin {
        name: TORCH_VIBRANT,
        files: TORCH_VIBRANT_FILES,
    },
    Builtin {
        name: CLEAR_VIEW,
        files: CLEAR_VIEW_FILES,
    },
];

pub(crate) fn source(path: &Path) -> Option<Source> {
    let dir = crate::shaderpack::discover::dir();
    PACKS.iter().find_map(|pack| {
        (path == dir.join(pack.name)).then_some(Source::Embedded { files: pack.files })
    })
}

pub(crate) fn is(path: &Path) -> bool {
    source(path).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn embedded(files: &[(&str, &[u8])]) -> Vec<String> {
        let mut embedded: Vec<String> = files.iter().map(|(path, _)| (*path).to_owned()).collect();
        embedded.sort();
        embedded
    }

    fn on_disk(folder: &str) -> Vec<String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/shaderpack/native/builtin")
            .join(folder);
        let mut on_disk = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let rel = path
                        .strip_prefix(&root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    on_disk.push(format!("/{rel}"));
                }
            }
        }
        on_disk.sort();
        on_disk
    }

    #[test]
    fn every_file_in_each_built_in_folder_is_embedded() {
        for pack in PACKS {
            let folder = match pack.name {
                TORCH_VIBRANT => "torch_vibrant",
                CLEAR_VIEW => "clear_view",
                other => panic!("no folder for {other}"),
            };
            assert_eq!(on_disk(folder), embedded(pack.files), "{}", pack.name);
        }
    }

    #[test]
    fn every_built_in_pack_is_clean() {
        for pack in PACKS {
            let report =
                super::super::check::check(&crate::shaderpack::discover::dir().join(pack.name));
            assert!(
                report.problems.is_empty() && report.skipped.is_empty(),
                "{}: {report}",
                pack.name
            );
        }
    }
}
