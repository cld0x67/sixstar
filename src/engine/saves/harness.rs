//! A drive, its game folder and helpers for the saves tests.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::tree::{Disk, FileSeen};
use super::{Build, Saves};
use crate::engine::find::CONFIG_FILE;
use crate::engine::state::{Folders, Settings, State};

pub(crate) const TITLE: &str = "0000A1B2";

pub(crate) struct Drive {
    pub(crate) root: tempfile::TempDir,
    pub(crate) folders: Folders,
}

impl Drive {
    pub(crate) fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let resolved = fs::canonicalize(root.path()).unwrap();
        #[cfg(windows)]
        let resolved = crate::engine::state::without_verbatim(resolved);
        let game = resolved.join("game");
        let exe = resolved.join("start.exe");
        write(&exe, b"MZ");
        write(
            &game.join(CONFIG_FILE),
            b"<Game><TitleId>a1b2</TitleId></Game>",
        );
        let folders = Folders {
            data: resolved.join("data"),
            config: resolved.join("config"),
        };
        let mut settings = Settings::default();
        settings.game_folder = Some(game);
        settings.game_exe = Some(exe);
        settings.save(&folders.config).unwrap();
        Self { root, folders }
    }

    pub(crate) fn open(&self) -> State {
        State::open(self.folders.clone()).unwrap()
    }

    pub(crate) fn saves(&self, state: &mut State) -> Saves {
        Saves::open(state.judge().unwrap(), state.settings()).unwrap()
    }

    pub(crate) fn shared(&self) -> PathBuf {
        self.folders.data.join("game/data").join(TITLE)
    }

    pub(crate) fn base(&self) -> PathBuf {
        self.folders.data.join("save-store").join(TITLE)
    }

    pub(crate) fn title(&self) -> u32 {
        0xa1b2
    }

    pub(crate) fn official(&self) -> Build {
        Build::official("r2")
    }

    pub(crate) fn scratch(&self) -> PathBuf {
        let root = fs::canonicalize(self.root.path()).unwrap();
        #[cfg(windows)]
        let root = crate::engine::state::without_verbatim(root);
        root.join("scratch")
    }
}

pub(crate) fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

pub(crate) fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut result = BTreeMap::new();
    let mut todo = vec![root.to_owned()];
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let bytes = if path.is_dir() {
                todo.push(path.clone());
                None
            } else if path.metadata().unwrap().len() == 0 {
                // Windows does not permit even a read of a held lock's byte range.
                Some(Vec::new())
            } else {
                Some(fs::read(&path).unwrap())
            };
            result.insert(path.strip_prefix(root).unwrap().to_owned(), bytes);
        }
    }
    result
}

pub(crate) fn seed(tree_root: &Path, slot: &[u8]) {
    write(&tree_root.join("saves/slot"), slot);
    write(&tree_root.join("saves/0003/v1/manifest"), b"manifest");
    write(&tree_root.join("storage/extra"), b"extra");
    write(&tree_root.join("settings.ini"), b"size=4");
    fs::create_dir_all(tree_root.join("storage/empty")).unwrap();
}

/// The file at `path` as a person sees it who agrees that an export replaces it.
pub(crate) fn seen(path: &Path) -> Option<FileSeen> {
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent).unwrap();
    Disk::open(parent).unwrap().file_seen(path).unwrap()
}

/// What exports left beside the archives in `folder`.
pub(crate) fn temporaries(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            name.starts_with(".sixstar-export-")
        })
        .collect()
}

pub(crate) fn work_gone(drive: &Drive) -> bool {
    !drive.base().join("set-work").exists()
}
