//! The Storage page's work beside the window: counting the data folder's parts, clearing the one a
//! person confirmed, and opening a part's folder in the desktop's file manager.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use super::{Message, Worker, deliver, words};
use crate::engine::fetch::Cancel;
use crate::engine::launch::{self, Holder};
use crate::engine::storage::{self, Clearable, Context, Measured, Part, Progress};
use crate::ui::screen::{
    Section, Stage, StorageBuild, StorageClear, StorageKind, StorageLine, StoragePage, StoragePart,
};

/// A count under way.
struct Measure {
    number: u64,
    folder: PathBuf,
    cancel: Cancel,
    thread: Option<thread::JoinHandle<()>>,
}

/// A clear under way.
struct Clear {
    number: u64,
    part: StorageClear,
    thread: Option<thread::JoinHandle<()>>,
}

#[derive(Default)]
pub(super) struct Work {
    /// Counts the counts begun; answers of an older one are dropped.
    measures: u64,
    counting: Option<Measure>,
    /// The folder the sizes on screen were counted in.
    counted: Option<PathBuf>,
    /// Counts the clears begun.
    clears: u64,
    clearing: Option<Clear>,
    /// Counts the clicks that opened a folder; answers of an older click are dropped.
    opens: u64,
    /// Whether the lines on screen are the sentence of a folder that could not open.
    open_failed: bool,
    /// A count is wanted as soon as the page is in front.
    refresh: bool,
}

impl Worker {
    /// The data folder the page counts and clears.
    fn storage_folder(&self) -> Option<PathBuf> {
        self.data_folder()
    }

    /// The Storage page came to the front: its sizes are counted again and old lines go.
    pub(super) fn storage_opened_page(&mut self) {
        self.storage.refresh = true;
        self.storage.open_failed = false;
        self.screen.storage.lines.clear();
    }

    /// Why CLEAR cannot be pressed now, one line; `None` while it can.
    pub(super) fn storage_blocked(&self) -> Option<String> {
        if self.storage.clearing.is_some() {
            return None;
        }
        // It holds the folder as every setup does, and only the person ends it.
        #[cfg(target_os = "linux")]
        if self.job.as_ref().is_some_and(|job| job.open) {
            return Some(words::STORAGE_WHILE_WINECFG.to_owned());
        }
        if let Some(folder) = self.storage_folder()
            && let Ok(holder) = launch::holder(&folder)
        {
            match holder {
                Some(Holder::Game) => return Some(words::STORAGE_WHILE_PLAYING.to_owned()),
                Some(Holder::Setup) => return Some(words::STORAGE_BUSY.to_owned()),
                None => {}
            }
        }
        if let Some(job) = &self.job {
            return Some(
                if job.kind.is_game() && job.started.is_some() {
                    words::STORAGE_WHILE_PLAYING
                } else {
                    words::STORAGE_BUSY
                }
                .to_owned(),
            );
        }
        if self.external_game.is_some() {
            return Some(words::STORAGE_WHILE_PLAYING.to_owned());
        }
        if self.shelf.working() || self.news.downloading() {
            return Some(words::STORAGE_BUSY.to_owned());
        }
        #[cfg(target_os = "linux")]
        if self.changing_mod() {
            return Some(words::STORAGE_BUSY.to_owned());
        }
        if let Some(sentence) = self.folder_refusal() {
            return Some(sentence);
        }
        if self.state.is_none() {
            return Some(words::FAULT.to_owned());
        }
        if self
            .judged
            .as_ref()
            .is_none_or(|(_, verdict)| verdict.is_err())
        {
            if let Some(sentence) = crate::ui::view::missing_file(&self.screen) {
                return Some(sentence.to_owned());
            }
            return Some(words::FAULT.to_owned());
        }
        None
    }

    /// The Storage page's state each screen: what a click can open now, why CLEAR is dimmed, and
    /// a count when the page opened anew, the folder changed or a clear ended.
    pub(super) fn show_storage(&mut self) {
        self.show_steam();
        if !self.screen.page.shows(Section::Storage) {
            return;
        }
        let folder = self.storage_folder();
        for row in &mut self.screen.storage.parts {
            row.openable = folder
                .as_deref()
                .and_then(|folder| part_folder(folder, row.part))
                .is_some();
        }
        self.screen.storage.blocked = self.storage_blocked();
        let stale =
            self.storage.counting.is_none() && self.storage.counted.as_ref() != folder.as_ref();
        if (self.storage.refresh || stale) && self.storage.clearing.is_none() {
            self.start_measure();
        }
    }

    fn start_measure(&mut self) {
        self.stop_measure();
        self.storage.refresh = false;
        let Some(folder) = self.storage_folder() else {
            self.screen.storage.counting = false;
            self.screen.storage.lines = vec![StorageLine {
                text: words::FAULT.to_owned(),
                error: true,
            }];
            return;
        };
        let updates = self.updates.clone();
        let card = self.known_card.clone();
        let settings = self
            .state
            .as_ref()
            .map_or_else(|| self.more.clone(), |state| state.settings().clone());
        self.storage.measures = self.storage.measures.wrapping_add(1);
        let number = self.storage.measures;
        let cancel = Cancel::default();
        self.storage.counting = Some(Measure {
            number,
            folder: folder.clone(),
            cancel: cancel.clone(),
            thread: None,
        });
        let lines = std::mem::take(&mut self.screen.storage.lines);
        let blocked = self.screen.storage.blocked.clone();
        *self.screen.storage = StoragePage {
            parts: StorageKind::for_platform(self.screen.platform)
                .iter()
                .copied()
                .map(|part| StoragePart {
                    part,
                    bytes: None,
                    builds: Vec::new(),
                    openable: false,
                })
                .collect(),
            total: 0,
            counting: true,
            clearing: None,
            lines,
            blocked,
        };
        let sender = self.sender.clone();
        let log = Arc::clone(&self.parts.log);
        let counted = folder;
        let thread = thread::Builder::new()
            .name("storage count".into())
            .spawn(move || {
                let context = Context {
                    updates: updates.as_deref(),
                    card: card.as_ref(),
                    settings: &settings,
                };
                let result = storage::measure(&counted, &context, &cancel, &mut |progress| {
                    deliver(&sender, Message::StorageProgress(number, progress));
                });
                deliver(&sender, Message::StorageMeasured(number, result));
            });
        match thread {
            Ok(thread) => {
                if let Some(measure) = &mut self.storage.counting {
                    measure.thread = Some(thread);
                }
            }
            Err(error) => {
                log(&format!("the storage count thread: {error}"));
                self.storage.counting = None;
                self.screen.storage.counting = false;
                self.screen.storage.lines = vec![StorageLine {
                    text: words::FAULT.to_owned(),
                    error: true,
                }];
            }
        }
    }

    fn stop_measure(&mut self) {
        if let Some(measure) = self.storage.counting.take() {
            measure.cancel.cancel();
            if let Some(thread) = measure.thread
                && let Err(panic) = thread.join()
            {
                std::panic::resume_unwind(panic);
            }
        }
    }

    /// What the count of this number has counted so far.
    pub(super) fn storage_progress(&mut self, number: u64, progress: &Progress) {
        if self
            .storage
            .counting
            .as_ref()
            .is_none_or(|measure| measure.number != number)
        {
            return;
        }
        let kind = kind_of(progress.part);
        let page = &mut self.screen.storage;
        if let Some(row) = page.parts.iter_mut().find(|row| row.part == kind) {
            row.bytes = Some(progress.bytes);
        }
        // The total and the bar stay of this one count's known rows, their sum.
        page.total = page
            .parts
            .iter()
            .filter_map(|row| row.bytes)
            .fold(0_u64, u64::saturating_add);
    }

    /// What the count of this number ended with.
    pub(super) fn storage_measured(
        &mut self,
        number: u64,
        result: Result<Measured, storage::Error>,
    ) {
        if self
            .storage
            .counting
            .as_ref()
            .is_none_or(|measure| measure.number != number)
        {
            return;
        }
        let Some(measure) = self.storage.counting.take() else {
            return;
        };
        if let Some(thread) = measure.thread
            && let Err(panic) = thread.join()
        {
            std::panic::resume_unwind(panic);
        }
        self.storage.counted = Some(measure.folder);
        match result {
            Ok(measured) => {
                self.screen.storage.parts = measured
                    .parts
                    .iter()
                    .map(|part| StoragePart {
                        part: kind_of(part.part),
                        bytes: Some(part.bytes),
                        builds: part
                            .builds
                            .iter()
                            .map(|build| {
                                let name = if build.name.is_empty() {
                                    build.id.clone()
                                } else {
                                    build.name.clone()
                                };
                                let name = if let Some(repository) = &build.repository {
                                    format!(
                                        "{name} ({})",
                                        crate::engine::builds::repository_name(repository)
                                    )
                                } else {
                                    name
                                };
                                let name = if build.version.is_empty() {
                                    name
                                } else {
                                    format!("{name} {}", build.version)
                                };
                                StorageBuild {
                                    name,
                                    bytes: build.bytes,
                                }
                            })
                            .collect(),
                        openable: false,
                    })
                    .collect();
                self.screen.storage.total = measured.total;
                self.screen.storage.counting = false;
            }
            Err(storage::Error::Cancelled) => {
                self.forget_storage_sizes();
                self.screen.storage.counting = false;
            }
            Err(error) => {
                self.log("counting the data folder", &error);
                self.forget_storage_sizes();
                self.screen.storage.counting = false;
                self.screen.storage.lines = vec![StorageLine {
                    text: words::storage_measure_problem(&error),
                    error: true,
                }];
            }
        }
    }

    /// The person confirmed the CLEAR of this part: clears it on a thread of its own.
    pub(super) fn storage_clear(&mut self, part: StorageClear) {
        if !self.screen.page.shows(Section::Storage) {
            return;
        }
        if self.storage.clearing.is_some()
            || self.storage.counting.is_some()
            || self.screen.storage.counting
        {
            return;
        }
        if self.storage_blocked().is_some() {
            return;
        }
        let Some(state) = self.state.as_mut() else {
            self.screen.storage.lines = vec![StorageLine {
                text: words::FAULT.to_owned(),
                error: true,
            }];
            return;
        };
        let data = match state.judge() {
            Ok(data) => data,
            Err(error) => {
                self.log_data_folder(&error);
                let text = words::start_error(&error, self.parts.home.as_deref());
                self.screen.storage.lines = vec![StorageLine { text, error: true }];
                return;
            }
        };
        let updates = self.updates.clone();
        let card = self.known_card.clone();
        let settings = state.settings().clone();
        self.storage.clears = self.storage.clears.wrapping_add(1);
        let number = self.storage.clears;
        self.storage.clearing = Some(Clear {
            number,
            part,
            thread: None,
        });
        // A look at the link's repository ends without a trace while files are cleared; the
        // clear's end asks anew.
        self.end_source_look(true);
        self.screen.storage.clearing = Some(part);
        self.screen.storage.lines.clear();
        self.storage.open_failed = false;
        let sender = self.sender.clone();
        let log = Arc::clone(&self.parts.log);
        let clearable = clearable_of(part);
        let thread = thread::Builder::new()
            .name("storage clear".into())
            .spawn(move || {
                let context = Context {
                    updates: updates.as_deref(),
                    card: card.as_ref(),
                    settings: &settings,
                };
                let result = storage::clear(&data, clearable, &context);
                drop(data);
                deliver(&sender, Message::StorageCleared(number, result));
            });
        match thread {
            Ok(thread) => {
                if let Some(clear) = &mut self.storage.clearing {
                    clear.thread = Some(thread);
                }
            }
            Err(error) => {
                log(&format!("the storage clear thread: {error}"));
                self.storage.clearing = None;
                self.screen.storage.clearing = None;
                self.screen.storage.lines = vec![StorageLine {
                    text: words::FAULT.to_owned(),
                    error: true,
                }];
            }
        }
    }

    /// What the clear of this number did and what it left.
    pub(super) fn storage_cleared(
        &mut self,
        number: u64,
        result: Result<storage::Cleared, storage::Error>,
    ) {
        if self
            .storage
            .clearing
            .as_ref()
            .is_none_or(|clear| clear.number != number)
        {
            return;
        }
        let Some(clear) = self.storage.clearing.take() else {
            return;
        };
        if let Some(thread) = clear.thread
            && let Err(panic) = thread.join()
        {
            std::panic::resume_unwind(panic);
        }
        self.screen.storage.clearing = None;
        match result {
            Ok(cleared) => {
                let mut lines = Vec::with_capacity(1 + cleared.stayed.len());
                lines.push(StorageLine {
                    text: words::storage_freed(cleared.freed),
                    error: false,
                });
                lines.extend(cleared.stayed.iter().map(|stayed| StorageLine {
                    text: words::storage_stayed(&stayed.path, stayed.why),
                    error: true,
                }));
                self.screen.storage.lines = lines;
                self.storage.open_failed = false;
                // Count the sizes again beside the lines.
                self.storage.counted = None;
                self.storage.refresh = true;
                // Cleared downloads are no longer on the disk the first-start line and the stars
                // count.
                if clear.part == StorageClear::DownloadedUpdates {
                    self.start_check();
                }
            }
            Err(error) => {
                self.log("clearing the data folder", &error);
                self.screen.storage.lines = vec![StorageLine {
                    text: words::storage_clear_problem(&error),
                    error: true,
                }];
            }
        }
    }

    /// Drops the sizes of a count that did not finish: what was never counted stays unknown.
    fn forget_storage_sizes(&mut self) {
        for row in &mut self.screen.storage.parts {
            row.bytes = None;
            row.builds.clear();
        }
        self.screen.storage.total = 0;
    }

    /// The person clicked a row: opens its folder in the file manager on a thread of its own.
    pub(super) fn storage_open(&mut self, part: StorageKind) {
        if !self.screen.page.shows(Section::Storage) {
            return;
        }
        let Some(folder) = self
            .storage_folder()
            .and_then(|folder| part_folder(&folder, part))
        else {
            return;
        };
        self.storage.opens = self.storage.opens.wrapping_add(1);
        let number = self.storage.opens;
        let portal = self.parts.portal.clone();
        let sender = self.sender.clone();
        let log = Arc::clone(&self.parts.log);
        let thread_log = Arc::clone(&log);
        if let Err(error) = thread::Builder::new()
            .name("storage open".into())
            .spawn(move || {
                let result = portal.open_folder(&folder);
                if let Err(error) = &result {
                    thread_log(&format!("opening {}: {error}", folder.display()));
                }
                deliver(&sender, Message::StorageOpened(number, result.is_ok()));
            })
        {
            log(&format!("the storage open thread: {error}"));
            self.storage.open_failed = true;
            self.screen.storage.lines = vec![StorageLine {
                text: words::STORAGE_OPEN_FAILED.to_owned(),
                error: true,
            }];
        }
    }

    /// Whether the click of this number opened its folder.
    pub(super) fn storage_opened(&mut self, number: u64, opened: bool) {
        if number != self.storage.opens {
            return;
        }
        if opened {
            if self.storage.open_failed {
                self.storage.open_failed = false;
                self.screen.storage.lines.clear();
            }
        } else {
            self.storage.open_failed = true;
            self.screen.storage.lines = vec![StorageLine {
                text: words::STORAGE_OPEN_FAILED.to_owned(),
                error: true,
            }];
        }
    }

    /// Play waits while a clear holds the data folder.
    pub(super) fn storage_stage(&self) -> Option<Stage> {
        self.storage
            .clearing
            .as_ref()
            .map(|_| Stage::Blocked(words::STORAGE_CLEARING_PLAY.to_owned()))
    }

    /// Whether a clear of the data folder's parts runs now.
    pub(super) fn storage_clearing(&self) -> bool {
        self.storage.clearing.is_some()
    }

    /// Cancels a count and waits for a clear before the window closes.
    pub(super) fn finish_storage(&mut self) {
        self.stop_measure();
        if let Some(clear) = self.storage.clearing.take()
            && let Some(thread) = clear.thread
            && let Err(panic) = thread.join()
        {
            std::panic::resume_unwind(panic);
        }
    }
}

fn kind_of(part: Part) -> StorageKind {
    match part {
        Part::GameData => StorageKind::GameData,
        Part::Proton => StorageKind::Proton,
        Part::WindowsFolder => StorageKind::WindowsFolder,
        Part::ShaderCache => StorageKind::ShaderCache,
        Part::DownloadedUpdates => StorageKind::DownloadedUpdates,
        Part::Logs => StorageKind::Logs,
    }
}

fn clearable_of(part: StorageClear) -> Clearable {
    match part {
        StorageClear::ShaderCache => Clearable::ShaderCache,
        StorageClear::DownloadedUpdates => Clearable::DownloadedUpdates,
        StorageClear::Logs => Clearable::Logs,
    }
}

/// The folder a part's row opens: the first folder the part really has, in the order its files
/// lie, so a row that shows bytes always opens something.
fn part_folder(data: &Path, part: StorageKind) -> Option<PathBuf> {
    let candidates: &[&[&str]] = match part {
        StorageKind::GameData => &[
            &["game", "data"],
            &["save-store"],
            &["game", "joined"],
            &["tools", ".mods"],
            &["tools", ".setup"],
            &["tools"],
            &["game"],
        ],
        StorageKind::Proton => &[
            &["tools", "proton"],
            &["game", "umu"],
            &["tools", "runtime"],
        ],
        StorageKind::WindowsFolder => &[&["game", "prefix"]],
        StorageKind::ShaderCache => &[&["game", "cache"]],
        StorageKind::DownloadedUpdates => &[&["tools"]],
        StorageKind::Logs => &[&["logs"]],
    };
    for relative in candidates {
        let mut folder = data.to_owned();
        for part in *relative {
            folder.push(part);
        }
        if folder.is_dir() {
            return Some(folder);
        }
    }
    (part == StorageKind::GameData && data.is_dir()).then(|| data.to_owned())
}
