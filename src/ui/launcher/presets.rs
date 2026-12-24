//! The person's own presets in the window: saving, updating, renaming and deleting them, and
//! exporting and importing larp's settings file.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use crate::engine::list::{Overrides, export};
use crate::engine::preset::{self, PresetError};
use crate::engine::update::Updates;
use crate::ui::screen::{Choice, GraphicsForm, GraphicsNotice, Spot};
use crate::ui::words;

use super::changes::read_import;
use super::{Message, Worker, deliver};

static TEMP: AtomicU64 = AtomicU64::new(0);

impl Worker {
    /// Opens the form that saves the current settings as a new own preset.
    pub(super) fn open_save_preset(&mut self) {
        if self.state.is_none() {
            return;
        }
        self.graphics_form = Some(GraphicsForm::Save { refused: None });
    }

    /// Opens the form that renames the chosen own preset, with its old name in it.
    pub(super) fn open_rename_preset(&mut self) {
        if self.state.is_none() {
            return;
        }
        let Some(from) = self.more.profile.own_name().map(str::to_owned) else {
            return;
        };
        self.graphics_form = Some(GraphicsForm::Rename {
            from,
            refused: None,
        });
    }

    /// The person typed in the name field: the old refusal no longer counts.
    pub(super) fn preset_name_edited(&mut self) {
        if let Some(GraphicsForm::Save { refused } | GraphicsForm::Rename { refused, .. }) =
            &mut self.graphics_form
        {
            *refused = None;
        }
    }

    /// The form's SAVE or Enter: saves a new own preset or renames the chosen one.
    pub(super) fn submit_preset(&mut self, name: &str) {
        if self.state.is_none() {
            return;
        }
        let Some(form) = self.graphics_form.clone() else {
            return;
        };
        let computer = self.computer();
        let Some(updates) = self.updates.clone() else {
            self.refuse_form(PresetError::UnknownListed);
            return;
        };
        let result = match &form {
            GraphicsForm::Save { .. } => with_list(
                &updates,
                &mut self.more,
                &computer,
                |settings, list, computer| preset::save_as(settings, list, computer, name),
            ),
            GraphicsForm::Rename { from, .. } => {
                with_list(&updates, &mut self.more, &computer, |settings, list, _| {
                    preset::rename(settings, list, from, name)
                })
            }
            _ => return,
        };
        match result {
            Ok(()) => {
                self.graphics_form = None;
                self.changed(Spot::Preset);
            }
            Err(error) => self.refuse_form(error),
        }
    }

    /// Saves the current settings into the chosen own preset and clears the single changes.
    pub(super) fn update_preset(&mut self) {
        if self.state.is_none() || self.more.profile_switches.is_empty() {
            return;
        }
        let Some(name) = self.more.profile.own_name().map(str::to_owned) else {
            return;
        };
        let computer = self.computer();
        let Some(updates) = self.updates.clone() else {
            return;
        };
        let result = with_list(
            &updates,
            &mut self.more,
            &computer,
            |settings, list, computer| preset::update(settings, list, computer, &name),
        );
        match result {
            Ok(()) => {
                self.graphics_notice = None;
                self.changed(Spot::Preset);
            }
            Err(error) => {
                self.graphics_notice = Some(GraphicsNotice {
                    text: words::preset_error(error),
                    failed: true,
                });
            }
        }
    }

    /// Deletes the own preset named, returning to the automatic pick when it was chosen.
    pub(super) fn delete_preset(&mut self, name: &str) {
        if self.state.is_none() {
            return;
        }
        match preset::delete(&mut self.more, name) {
            Ok(()) => {
                self.graphics_form = None;
                self.graphics_notice = None;
                self.changed(Spot::Preset);
            }
            Err(error) => {
                self.graphics_notice = Some(GraphicsNotice {
                    text: words::preset_error(error),
                    failed: true,
                });
            }
        }
    }

    fn refuse_form(&mut self, error: PresetError) {
        let refused = Some(words::preset_error(error));
        if let Some(
            GraphicsForm::Save { refused: current }
            | GraphicsForm::Rename {
                refused: current, ..
            },
        ) = &mut self.graphics_form
        {
            *current = refused;
        }
    }

    /// EXPORT on the card: asks the desktop where to save larp's settings file.
    pub(super) fn ask_export(&mut self) {
        if self.state.is_none() || self.exporting.is_some() || self.importing.is_some() {
            return;
        }
        self.graphics_notice = None;
        self.graphics_form = None;
        self.choose(Choice::ExportSave);
    }

    /// IMPORT on the card: asks the desktop which settings file to read.
    pub(super) fn ask_import(&mut self) {
        if self.state.is_none() || self.exporting.is_some() || self.importing.is_some() {
            return;
        }
        self.graphics_notice = None;
        self.graphics_form = None;
        self.choose(Choice::SettingsFile);
    }

    /// A path typed for an export where no desktop dialog opened.
    pub(super) fn export_typed(&mut self, text: &str) {
        self.graphics_form = None;
        if self.state.is_none() || text.is_empty() {
            return;
        }
        self.start_export(PathBuf::from(text));
    }

    /// A path typed for an import where no desktop dialog opened.
    pub(super) fn import_typed(&mut self, text: &str) {
        self.graphics_form = None;
        if self.state.is_none() || text.is_empty() {
            return;
        }
        self.start_import(PathBuf::from(text));
    }

    /// Writes larp's settings export to `path` beside the window.
    pub(super) fn start_export(&mut self, path: PathBuf) {
        if self.state.is_none() || self.exporting.is_some() {
            return;
        }
        let computer = self.computer();
        let effective = self.effective_preset(&computer);
        let bytes = export::render(&effective).into_bytes();
        self.export_seq = self.export_seq.wrapping_add(1);
        let number = self.export_seq;
        self.exporting = Some(number);
        let sender = self.sender.clone();
        let log = Arc::clone(&self.parts.log);
        let spawned = thread::Builder::new()
            .name("export settings".to_owned())
            .spawn(move || {
                let result = write_export(&path, &bytes).map(|()| path);
                deliver(&sender, Message::Exported(number, result));
            });
        if let Err(error) = spawned {
            log(&format!("the export settings thread: {error}"));
            self.exporting = None;
            self.graphics_notice = Some(GraphicsNotice {
                text: words::export_failed(&error),
                failed: true,
            });
        }
    }

    /// Reads larp's settings export at `path` beside the window.
    pub(super) fn start_import(&mut self, path: PathBuf) {
        if self.state.is_none() || self.importing.is_some() {
            return;
        }
        self.import_seq = self.import_seq.wrapping_add(1);
        let number = self.import_seq;
        self.importing = Some(number);
        let sender = self.sender.clone();
        let log = Arc::clone(&self.parts.log);
        let overrides = Overrides::of(&self.more);
        let spawned = thread::Builder::new()
            .name("import settings".to_owned())
            .spawn(move || {
                let result = read_import(&path, log.as_ref(), overrides);
                deliver(&sender, Message::Imported(number, result));
            });
        if let Err(error) = spawned {
            self.log("the import settings thread", &error);
            self.importing = None;
            self.graphics_notice = Some(GraphicsNotice {
                text: words::import_failed(words::ImportProblem::Unreadable),
                failed: true,
            });
        }
    }

    /// What the export thread wrote.
    pub(super) fn exported(&mut self, number: u64, result: Result<PathBuf, io::Error>) {
        if self.exporting != Some(number) {
            return;
        }
        self.exporting = None;
        match result {
            Ok(path) => {
                let saved = display_path(&path);
                self.graphics_notice = Some(GraphicsNotice {
                    text: words::export_saved(&saved, self.parts.home.as_deref()),
                    failed: false,
                });
            }
            Err(error) => {
                self.log("the export of the settings", &error);
                self.graphics_notice = Some(GraphicsNotice {
                    text: words::export_failed(&error),
                    failed: true,
                });
            }
        }
    }

    /// What the import thread read.
    pub(super) fn imported(
        &mut self,
        number: u64,
        result: Result<export::Import, words::ImportProblem>,
    ) {
        if self.importing != Some(number) {
            return;
        }
        self.importing = None;
        match result {
            Ok(import) => {
                let imported = import.settings.len();
                let skipped = import.skipped;
                let proton_switches = !import.switch_decided.is_empty();
                let custom = import
                    .settings
                    .iter()
                    .filter(|setting| setting.custom().is_some())
                    .count();
                import.apply(&mut self.more.profile_switches);
                for setting in &import.settings {
                    self.more.decided(setting.name());
                }
                self.graphics_notice = Some(GraphicsNotice {
                    text: words::import_done(imported, skipped, proton_switches, custom),
                    failed: false,
                });
                self.changed(Spot::Preset);
            }
            Err(problem) => {
                self.graphics_notice = Some(GraphicsNotice {
                    text: words::import_failed(problem),
                    failed: true,
                });
            }
        }
    }
}

fn with_list<T>(
    updates: &Arc<Updates>,
    settings: &mut crate::engine::state::Settings,
    computer: &crate::engine::preset::Computer,
    read: impl FnOnce(
        &mut crate::engine::state::Settings,
        &crate::engine::list::List,
        &crate::engine::preset::Computer,
    ) -> T,
) -> T {
    updates.with_lists(|lists| read(settings, lists.current(), computer))
}

/// The path of an exported file for the window's line: canonical, without the `\\?\` prefix
/// Windows' `canonicalize` adds, which hides the home folder from the window's `~` shortening.
fn display_path(path: &Path) -> PathBuf {
    crate::engine::state::resolve(path)
}

/// Writes `bytes` whole to `path`, through a new file beside it and one rename, so that a kill
/// or a full disk leaves either the old file or the whole new one and no partial file.
fn write_export(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "it has no file name",
        ));
    }
    let parent = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if path.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            "it is a folder",
        ));
    }
    let sequence = TEMP.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(
        ".sixstar-export-{}-{sequence}.tmp",
        std::process::id()
    ));
    let written = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        #[cfg(target_os = "linux")]
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if written.is_err() {
        drop(fs::remove_file(&temporary));
    }
    written
}

#[cfg(test)]
mod tests {
    use super::display_path;

    /// R1 F8: the exported file's path loses the `\\?\` prefix Windows' `canonicalize` adds, so the
    /// line under the preset card can name the home folder as `~`.
    #[test]
    fn an_exported_files_path_has_no_verbatim_prefix() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("export.ini");
        std::fs::write(&file, b"x").expect("write the file");
        let shown = display_path(&file);
        let text = shown.to_string_lossy();
        assert!(!text.starts_with(r"\\?\"), "{text:?}");
        assert_eq!(shown.file_name(), Some(std::ffi::OsStr::new("export.ini")));
        #[cfg(unix)]
        assert_eq!(
            shown,
            std::fs::canonicalize(&file).expect("the canonical path")
        );
        #[cfg(windows)]
        {
            let canonical = std::fs::canonicalize(&file).expect("the canonical path");
            assert!(
                canonical.to_string_lossy().starts_with(r"\\?\"),
                "{canonical:?}"
            );
            assert_eq!(text, canonical.to_string_lossy()[4..]);
        }
    }
}
