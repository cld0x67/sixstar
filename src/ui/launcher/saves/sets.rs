//! The save sets' operations on the page: every act carries the receipt its card showed, its
//! result stands on that card, and a question is answered only about the set it named.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::super::{Message, Worker, deliver};
use super::{Work, row};
use crate::engine::builds;
use crate::engine::saves::{
    ArchiveError, Backup, Build, Destination, Error, FileSeen, Inventory, Kind, NamedSet,
    NamedSource, SetError, SourceProblem,
};
use crate::engine::state::resolve;
use crate::ui::screen::Choice;
use crate::ui::{
    BackupRow, Page, PathTyping, PortalError, SaveAction, SaveQuestion, SaveState, SetCard,
    SetTarget, words,
};

/// A set card whose set changed or went, or whose click came from an older list.
pub(super) const CHANGED_SET: &str = "The saves changed. Try again.";
/// Another act was pressed while a window of the desktop is waited for.
const CHOOSING: &str = "The file window hasn't answered yet.";
/// A set without progress, where another says its size.
const NO_SAVES: &str = "No saves yet";

/// What a job of the save sets carries beyond the old ones.
#[derive(Default)]
pub(super) struct JobExtra {
    pub(super) backup: Option<Backup>,
    pub(super) named: Option<NamedSet>,
    pub(super) build: Option<Build>,
    pub(super) identity: Option<String>,
    pub(super) path: Option<PathBuf>,
    /// The person agreed that a move replaces the progress it goes over.
    pub(super) confirmed: bool,
    pub(super) agreed: Agreed,
    pub(super) target: Option<SetTarget>,
    pub(super) card_key: Option<String>,
}

/// Which file at an export's path the person agreed to lose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Agreed {
    /// None: nobody asked about one.
    #[default]
    Nothing,
    /// The one the desktop's window asked about, which opened at this moment.
    InWindow(SystemTime),
    /// The one the page asked about.
    File(FileSeen),
}

impl Agreed {
    /// That file, as it was then.
    pub(super) fn file(self, path: &Path) -> Option<FileSeen> {
        match self {
            Self::Nothing => None,
            Self::InWindow(opened) => FileSeen::since_before(path, opened),
            Self::File(file) => Some(file),
        }
    }
}

/// What a save-set job did, for the card it was about.
pub(super) enum Outcome {
    Nothing,
    Copied(NamedSet),
    Renamed(NamedSet),
    Imported(NamedSet),
    Exported(PathBuf),
    Deleted,
    Moved,
    AskUse {
        named: NamedSet,
        destination: Destination,
    },
    AskExport {
        target: SetTarget,
        path: PathBuf,
        file: FileSeen,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Naming {
    /// The named set's identity digest, without its `named:` receipt prefix.
    receipt: String,
    key: String,
    /// 1 the given name of a new set, 2 renaming.
    mode: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Running {
    /// The card key, or `None` for the import work under the heading.
    card: Option<String>,
    label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AskKind {
    Delete,
    Use,
    /// The export's path and the file that lies there.
    ReplaceExport {
        path: PathBuf,
        file: FileSeen,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Ask {
    kind: AskKind,
    target: SetTarget,
    card: String,
    text: String,
    risky_text: String,
    risky_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Typing {
    export: bool,
    target: Option<SetTarget>,
    card: Option<String>,
    name: String,
    why: String,
    folder: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Pending {
    Export {
        target: SetTarget,
        card: String,
        name: String,
    },
    Import {
        folder: bool,
    },
}

/// A window of the desktop that was asked for a path and has not answered. The desktop can leave
/// it so for good: an answer counts only under the number of the window that is waited for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Choosing {
    number: u32,
    opened: SystemTime,
    pending: Pending,
}

/// Clears what the page said about its cards when the person leaves it.
pub(super) fn leave_page(work: &mut Work) {
    work.done.clear();
    work.problems.clear();
    work.set_problem = None;
    work.typing = None;
    work.question = None;
    work.naming = None;
    work.choice = None;
    work.open.clear();
    if !work.writing {
        work.work = None;
    }
}

fn named_key(named: &NamedSet) -> String {
    format!("named:{}", named.number())
}

fn made_at(backup: &Backup) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(backup.seconds)
}

fn backup_set_label(backup: &Backup) -> String {
    if backup.private {
        format!("{} saves", backup.build.name)
    } else {
        words::SHARED_SAVES.to_owned()
    }
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn shown_path(path: &Path, home: Option<&Path>) -> String {
    let shown = match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.to_string_lossy()),
        None => path.to_string_lossy().into_owned(),
    };
    shown.replace(char::is_control, "\u{fffd}")
}

fn file_stem(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        let ch = if ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.' | '+') {
            ch
        } else {
            '-'
        };
        if out.len() + ch.len_utf8() > 120 {
            break;
        }
        out.push(ch);
    }
    let trimmed = out.trim_matches(|ch: char| ch == ' ' || ch == '.');
    if trimmed.is_empty() {
        "Saves".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// The sentence under a card or the heading for a refusal, naming the folder a link or a held
/// file blocks where there is one.
pub(super) fn refusal(
    error: &SetError,
    folder: Option<&Path>,
    target: Option<&SetTarget>,
    home: Option<&Path>,
) -> String {
    match error {
        SetError::NameTaken => "That name is taken. Pick another.".to_owned(),
        SetError::BadName => {
            "A name can have 1 to 80 characters and no line breaks or control characters."
                .to_owned()
        }
        SetError::Path => "Enter a full path.".to_owned(),
        SetError::Archive(error) => archive_refusal(error),
        SetError::InSet { folder, error } => saves_refusal(error, Some(folder), target, home),
        SetError::DestinationFolder { path } => format!(
            "The export destination is a folder: {}. Enter a file name.",
            shown_path(path, home)
        ),
        SetError::DestinationLink { path } => format!(
            "The export destination is a link or special file: {}. Choose another path.",
            shown_path(path, home)
        ),
        SetError::DestinationMissing { path } => {
            format!("The folder {} wasn't found.", shown_path(path, home))
        }
        SetError::DestinationUnwritable { path } => format!(
            "Couldn't write the export to {}. Check the folder permissions.",
            shown_path(path, home)
        ),
        SetError::DestinationExists { path, .. } => format!(
            "A file already exists at {}. Choose another path.",
            shown_path(path, home)
        ),
        SetError::Source { path, problem } => source_refusal(path, *problem, home),
        SetError::Saves(error) => saves_refusal(error, folder, target, home),
    }
}

fn source_refusal(path: &Path, problem: SourceProblem, home: Option<&Path>) -> String {
    let shown = shown_path(path, home);
    match problem {
        SourceProblem::Missing => format!("The file or folder {shown} wasn't found."),
        SourceProblem::Unreadable => format!("Couldn't read {shown}. Check its permissions."),
        SourceProblem::Changed => {
            format!("The file or folder {shown} changed while it was read. Try again.")
        }
        SourceProblem::Link => {
            format!("The file or folder {shown} is a link or special file. Choose another path.")
        }
        SourceProblem::OtherDrive => format!(
            "The save set crosses into another drive at {shown}. Copy it to one drive first."
        ),
    }
}

fn integrity_refusal(target: Option<&SetTarget>) -> String {
    match target {
        Some(SetTarget::Backup(_)) => super::problem(&Error::Integrity).to_owned(),
        Some(SetTarget::Named(_)) => {
            "The save set's files don't match its record. Delete it and make a new copy.".to_owned()
        }
        Some(SetTarget::Shared | SetTarget::Own { .. }) => CHANGED_SET.to_owned(),
        None => "The imported save set doesn't match its record. Import it again.".to_owned(),
    }
}

fn saves_refusal(
    error: &Error,
    folder: Option<&Path>,
    target: Option<&SetTarget>,
    home: Option<&Path>,
) -> String {
    // A failed install or cleanup keeps its own decision sentence, as on the old backup page.
    if error.interrupted().is_some() {
        return super::problem(error).to_owned();
    }
    match error {
        Error::Changed => CHANGED_SET.to_owned(),
        Error::Integrity => integrity_refusal(target),
        Error::Unsafe => match folder {
            Some(folder) => format!(
                "Remove links and special files from {} first.",
                shown_path(folder, home)
            ),
            None => super::problem(error).to_owned(),
        },
        Error::Removal(_) => match folder {
            Some(folder) => format!(
                "Couldn't remove the save files in {}. Close any program using them or check the \
                 folder permissions, then try again.",
                shown_path(folder, home)
            ),
            None => super::problem(error).to_owned(),
        },
        Error::Left(_) => match folder {
            Some(folder) => format!(
                "Some save files in {} couldn't be removed and stay in the list. Close any \
                 program using them, then try again.",
                shown_path(folder, home)
            ),
            None => super::problem(error).to_owned(),
        },
        Error::Recovery => match folder {
            Some(folder) => format!(
                "Couldn't recover the interrupted restore in {}. Keep its files intact.",
                shown_path(folder, home)
            ),
            None => super::problem(error).to_owned(),
        },
        Error::File(error) if error.kind() == std::io::ErrorKind::NotFound => {
            "The file or folder wasn't found.".to_owned()
        }
        Error::File(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
            ) =>
        {
            "Not enough room for the save files. Free up space and try again.".to_owned()
        }
        Error::File(_) => match folder {
            Some(folder) => format!(
                "Couldn't access the save files in {}. Check the folder permissions.",
                shown_path(folder, home)
            ),
            None => super::problem(error).to_owned(),
        },
        other => super::problem(other).to_owned(),
    }
}

/// Why an archive or a folder was not read as a save set: one sentence for each kind.
fn archive_refusal(error: &ArchiveError) -> String {
    match error {
        ArchiveError::Traversal => "The archive has an entry that climbs out of its folder.".into(),
        ArchiveError::Absolute => "The archive has an absolute path.".into(),
        ArchiveError::Link => "The archive holds a link.".into(),
        ArchiveError::Special => "The archive holds a special file.".into(),
        ArchiveError::Duplicate { first, second } => {
            format!("The archive holds two files that differ only by case: {first} and {second}.")
        }
        ArchiveError::Repeated => "The archive holds two entries with the same name.".into(),
        ArchiveError::DeviceName => "A file in the archive uses a Windows device name.".into(),
        ArchiveError::Trailing => "A file in the archive ends with a dot or a space.".into(),
        ArchiveError::BadName => {
            "A file in the archive has a character Windows doesn't allow.".into()
        }
        ArchiveError::Encrypted => "The archive is encrypted.".into(),
        ArchiveError::Compression => "The archive uses a compression SixStar can't read.".into(),
        ArchiveError::TooManyEntries => "The archive holds more than 4,096 entries.".into(),
        ArchiveError::ArchiveTooLarge => "The archive is larger than 64 MB.".into(),
        ArchiveError::TooLarge => "The files in the archive are larger than 96 MB.".into(),
        ArchiveError::TooDeep => "The archive has folders more than ten deep.".into(),
        ArchiveError::FolderAsFile => "The archive has a folder where a file belongs.".into(),
        ArchiveError::FileAsFolder => "The archive has a file where a folder belongs.".into(),
        ArchiveError::Corrupt => "The archive is damaged or isn't a zip file.".into(),
        ArchiveError::BadRecord => "The save record in the archive isn't one SixStar wrote.".into(),
        ArchiveError::MissingMember => {
            "A file the archive's record names is missing from it.".into()
        }
        ArchiveError::ExtraMember => "The archive holds a file its record doesn't name.".into(),
        ArchiveError::SizeMismatch => "A file's size doesn't match the archive's record.".into(),
        ArchiveError::HashMismatch => "A file's contents don't match the archive's record.".into(),
        ArchiveError::WrongTitle { .. } => "This save set belongs to another game.".into(),
        ArchiveError::Shape => "The folder or archive isn't a save set for this game.".into(),
        ArchiveError::NoSaves => "The save set has no saves in it.".into(),
        ArchiveError::Unexpected => "The save set holds an unexpected file at its top.".into(),
    }
}

/// The folder a card's set lies in, for a refusal that names it.
pub(super) fn target_folder(
    work: &Work,
    target: Option<&SetTarget>,
    title: Option<u32>,
    data: Option<&Path>,
) -> Option<PathBuf> {
    let data = data?;
    let title = title?;
    let hex = format!("{title:08X}");
    let store = data.join("save-store").join(&hex);
    match target {
        None => Some(store),
        Some(SetTarget::Shared) => Some(data.join("game/data").join(&hex)),
        Some(SetTarget::Own { build, .. }) => Some(
            store
                .join("sets")
                .join(crate::engine::saves::key(
                    (!build.is_empty()).then_some(build.as_str()),
                ))
                .join(&hex),
        ),
        Some(SetTarget::Named(identity)) => work
            .named
            .iter()
            .find(|named| named.identity() == *identity)
            .map(NamedSet::contents)
            .or(Some(store)),
        Some(SetTarget::Backup(identity)) => work
            .backups
            .iter()
            .find(|backup| backup.identity() == *identity)
            .map(Backup::contents)
            .or(Some(store)),
    }
}

impl Worker {
    pub(super) fn apply_inventory(&mut self, inventory: &Inventory) {
        self.saves.named.clone_from(&inventory.named);
        self.saves.own.clone_from(&inventory.own);
        self.saves.shared_bytes = inventory.shared_bytes;
        self.saves.shared_progress = inventory.shared_progress;
        self.saves.seen = true;
    }

    pub(super) fn set_action(&mut self, action: SaveAction) {
        match action {
            SaveAction::NameEdited(target) => {
                self.name_edited(&target);
                return;
            }
            SaveAction::CancelNaming(target) => {
                self.cancel_naming(&target);
                return;
            }
            SaveAction::CancelTyping => {
                self.saves.typing = None;
                return;
            }
            SaveAction::Answer(risky) => {
                self.answer_question(risky);
                return;
            }
            _ => {}
        }
        if let Some(why) = self.unanswered() {
            self.refuse_saves(why.to_owned());
            return;
        }
        if !self.current_saves() {
            return;
        }
        let ready = matches!(
            self.screen.saves.state,
            SaveState::Ready | SaveState::Missing
        );
        if !ready {
            let blocked = self.saves.blocked.clone();
            self.refuse_saves(blocked.unwrap_or_else(|| "The saves aren't ready yet.".to_owned()));
            return;
        }
        self.saves.notice = None;
        self.screen.saves.notice = None;
        match action {
            SaveAction::Copy(target) => self.copy_set(&target),
            SaveAction::Export(target) => self.export_set(&target),
            SaveAction::ExportPath(text) => self.set_export_typed(&text),
            SaveAction::ExportDialog => self.export_dialog(),
            SaveAction::RenameStart(target) => self.rename_start(&target),
            SaveAction::Rename(target, name) => self.rename_set(&target, &name),
            SaveAction::Delete(target) => self.delete_set(&target),
            SaveAction::Use(target) => self.use_set(&target),
            SaveAction::Import => self.import_dialog(false),
            SaveAction::ImportFolder => self.import_dialog(true),
            SaveAction::ImportPath(text) => self.set_import_typed(&text),
            SaveAction::ImportChoose => self.import_choose(),
            _ => {}
        }
    }

    /// Closes the boxes that stand over the page while a game or another job holds it.
    pub(super) fn clear_save_boxes(&mut self) {
        self.saves.question = None;
        self.saves.typing = None;
        self.saves.naming = None;
    }

    /// What the person has to answer before Saves does anything else.
    pub(super) fn unanswered(&self) -> Option<&'static str> {
        if self.saves.choice.is_some() {
            Some(CHOOSING)
        } else {
            self.saves.question.is_some().then_some(super::BUSY)
        }
    }

    /// Opens the desktop's window for `pending`. No other chooser and no start of the game waits
    /// for its answer.
    fn choose_for_saves(&mut self, pending: Pending) {
        self.forget_kept_play();
        self.saves.choices = self.saves.choices.wrapping_add(1);
        let number = self.saves.choices;
        let choice = match &pending {
            Pending::Export { name, .. } => Choice::SaveSet { name: name.clone() },
            Pending::Import { folder: true } => Choice::SaveFolder,
            Pending::Import { folder: false } => Choice::SaveArchive,
        };
        self.saves.choice = Some(Choosing {
            number,
            opened: SystemTime::now(),
            pending,
        });
        let portal = self.parts.portal.clone();
        let sender = self.sender.clone();
        let opened = thread::Builder::new()
            .name("save chooser".into())
            .spawn(move || {
                let answer = portal.choose(choice, None);
                deliver(&sender, Message::SaveChosen(number, answer));
            });
        if let Err(error) = opened {
            self.log("the save chooser's thread", &error);
            self.saves.choice = None;
            self.refuse_saves(words::FAULT.to_owned());
        }
    }

    pub(crate) fn save_chosen(
        &mut self,
        number: u32,
        answer: Result<Option<PathBuf>, PortalError>,
    ) {
        let Some(Choosing {
            opened, pending, ..
        }) = self
            .saves
            .choice
            .take_if(|choosing| choosing.number == number)
        else {
            return;
        };
        if self.screen.page != Page::Saves {
            return;
        }
        match answer {
            Ok(None) => {}
            Ok(Some(path)) => {
                if !self.current_saves() {
                    return;
                }
                match pending {
                    Pending::Export { target, card, .. } => {
                        self.start_set_export(target, card, path, Agreed::InWindow(opened));
                    }
                    Pending::Import { .. } => self.start_set_import(path),
                }
            }
            Err(error) => {
                self.log("the desktop's window for a save set", &error);
                let why = self.unopened_chooser(&error);
                self.saves.typing = Some(match pending {
                    Pending::Export { target, card, name } => Typing {
                        export: true,
                        target: Some(target),
                        card: Some(card),
                        name,
                        why,
                        folder: false,
                    },
                    Pending::Import { folder } => Typing {
                        export: false,
                        target: None,
                        card: None,
                        name: String::new(),
                        why,
                        folder,
                    },
                });
            }
        }
    }

    /// Brings the lists to what a finished act left, for the time until the next look at the disk.
    pub(super) fn keep_outcome(&mut self, outcome: &Outcome, target: Option<&SetTarget>) {
        let saves = &mut self.saves;
        match outcome {
            Outcome::Copied(created) | Outcome::Imported(created) => {
                saves.named.insert(0, created.clone());
            }
            Outcome::Renamed(updated) => {
                for named in &mut saves.named {
                    if named.number() == updated.number() {
                        named.clone_from(updated);
                    }
                }
            }
            Outcome::Deleted | Outcome::Moved => match target {
                Some(SetTarget::Named(identity)) => {
                    saves.named.retain(|named| named.identity() != *identity);
                }
                Some(SetTarget::Backup(identity)) => {
                    saves
                        .backups
                        .retain(|backup| backup.identity() != *identity);
                }
                Some(SetTarget::Own { build, .. }) => saves.own.retain(|set| set.build != *build),
                Some(SetTarget::Shared) | None => {}
            },
            Outcome::Nothing
            | Outcome::Exported(_)
            | Outcome::AskUse { .. }
            | Outcome::AskExport { .. } => {}
        }
    }

    pub(super) fn settle_outcome(&mut self, outcome: Outcome, card_key: Option<&str>) {
        self.saves.work = None;
        match outcome {
            Outcome::Nothing => {}
            Outcome::Copied(created) | Outcome::Imported(created) => {
                let key = named_key(&created);
                self.saves.naming = Some(Naming {
                    receipt: created.identity(),
                    key: key.clone(),
                    mode: 1,
                });
                self.saves.open.clone_from(&key);
                self.saves.open_serial = self.saves.open_serial.wrapping_add(1);
                self.saves.problems.remove(&key);
                if self
                    .saves
                    .typing
                    .as_ref()
                    .is_some_and(|typed| !typed.export)
                {
                    self.saves.typing = None;
                }
            }
            Outcome::Renamed(updated) => {
                let key = named_key(&updated);
                if self
                    .saves
                    .naming
                    .as_ref()
                    .is_some_and(|naming| naming.key == key)
                {
                    self.saves.naming = None;
                }
                self.saves.problems.remove(&key);
            }
            Outcome::Exported(path) => {
                if let Some(key) = card_key {
                    let shown = shown_path(&resolve(&path), self.parts.home.as_deref());
                    self.saves
                        .done
                        .insert(key.to_owned(), format!("Exported to {shown}."));
                }
            }
            Outcome::Deleted | Outcome::Moved => {
                if let Some(key) = card_key {
                    self.saves.problems.remove(key);
                    self.saves.done.remove(key);
                    if self
                        .saves
                        .naming
                        .as_ref()
                        .is_some_and(|naming| naming.key == key)
                    {
                        self.saves.naming = None;
                    }
                }
            }
            Outcome::AskUse { named, destination } => {
                self.ask_use(&named, destination);
            }
            Outcome::AskExport { target, path, file } => {
                if let Some(card) = card_key {
                    self.ask_replace(target, card, path, file);
                }
            }
        }
    }

    pub(super) fn settle_set_failure(
        &mut self,
        card_key: Option<&str>,
        sentence: String,
        error: &SetError,
    ) {
        self.saves.work = None;
        if let Some(key) = card_key {
            self.saves.problems.insert(key.to_owned(), sentence);
        } else {
            self.saves.set_problem = Some(sentence);
        }
        if matches!(error.save_error(), Some(Error::Busy)) {
            self.saves.blocked = None;
        }
        self.saves.notice = None;
        self.screen.saves.notice = None;
        let refresh = matches!(
            error.save_error(),
            Some(
                Error::Changed
                    | Error::Integrity
                    | Error::Unsafe
                    | Error::Removal(_)
                    | Error::Left(_)
                    | Error::File(_)
                    | Error::Recovery
                    | Error::Busy
            )
        ) || matches!(
            error,
            SetError::DestinationFolder { .. }
                | SetError::DestinationLink { .. }
                | SetError::DestinationMissing { .. }
                | SetError::DestinationUnwritable { .. }
                | SetError::DestinationExists { .. }
                | SetError::Source { .. }
        );
        if refresh {
            self.refresh_saves();
        }
        self.screen.saves.state = if self.saves.blocked.is_some() {
            SaveState::Missing
        } else {
            SaveState::Ready
        };
    }

    fn stale_sets(&mut self) {
        self.saves.notice = Some(CHANGED_SET.to_owned());
        self.refuse_saves(CHANGED_SET.to_owned());
        self.refresh_saves();
    }

    fn begin_set_job(&mut self, action: SaveAction, extra: JobExtra, running: Running) {
        let working = self.job.is_some() || self.saves.reading || self.saves.writing;
        if let Some(why) = working.then_some(super::BUSY).or_else(|| self.unanswered()) {
            let busy = why.to_owned();
            if let Some(card) = running.card {
                self.saves.problems.insert(card, busy);
            } else {
                self.saves.set_problem = Some(busy);
            }
            self.count_answer();
            return;
        }
        self.saves.work = Some(running);
        self.saves.question = None;
        self.launch_save(action, extra);
        if self.screen.saves.state == SaveState::Failed {
            self.saves.work = None;
        }
    }

    fn current_build_label(&self) -> String {
        let current = self
            .data_folder()
            .and_then(|data| builds::saves_build_id(&self.more, &data));
        self.saves_build_label(current.as_deref())
    }

    fn destination_label(&self, destination: Destination) -> String {
        match destination {
            Destination::Shared => words::SHARED_SAVES.to_owned(),
            Destination::Own => format!("{} saves", self.current_build_label()),
        }
    }

    fn destination_progress(&self, destination: Destination) -> bool {
        match destination {
            Destination::Shared => self.saves.shared_progress,
            Destination::Own => {
                let current = self
                    .data_folder()
                    .and_then(|data| builds::saves_build_id(&self.more, &data))
                    .unwrap_or_default();
                self.saves
                    .own
                    .iter()
                    .any(|set| set.build == current && set.progress)
            }
        }
    }

    fn neutral_build_name(&self, build_id: &str) -> String {
        if build_id.is_empty() || super::larp_saves_id(build_id) {
            crate::engine::builds::LARP.to_owned()
        } else {
            self.build_name(build_id)
        }
    }

    fn own_build(&self, build_id: &str) -> Build {
        let name: String = self.neutral_build_name(build_id).chars().take(64).collect();
        Build {
            id: (!build_id.is_empty()).then(|| build_id.to_owned()),
            name,
            version: Build::UNKNOWN.into(),
            repository: None,
        }
    }

    /// A typed path: `~` is this computer's home, and an absolute path with `..` is the path it
    /// leads to, as the Folders page takes one.
    fn typed_path(&self, text: &str) -> PathBuf {
        let mut path = PathBuf::from(text);
        if let Some(home) = &self.parts.home {
            if let Some(rest) = text.strip_prefix("~/") {
                path = home.join(rest);
            } else if text == "~" {
                path.clone_from(home);
            }
        }
        if path.is_absolute()
            && path
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
        {
            path = crate::engine::state::resolve(&path);
        }
        path
    }

    fn card_key(&self, target: &SetTarget) -> Option<String> {
        match target {
            SetTarget::Shared => self.saves.seen.then(|| "shared".to_owned()),
            SetTarget::Own { build, identity } => self
                .saves
                .own
                .iter()
                .find(|set| set.build == *build && set.identity == *identity)
                .map(|_| format!("own:{build}")),
            SetTarget::Named(identity) => self
                .saves
                .named
                .iter()
                .find(|named| named.identity() == *identity)
                .map(named_key),
            SetTarget::Backup(identity) => self
                .saves
                .backups
                .iter()
                .find(|backup| backup.identity() == *identity)
                .map(|backup| format!("backup:{}", backup.identity())),
        }
    }

    fn resolve_extra(&self, target: &SetTarget, card: &str) -> Result<JobExtra, Error> {
        let mut extra = JobExtra {
            target: Some(target.clone()),
            card_key: Some(card.to_owned()),
            ..JobExtra::default()
        };
        match target {
            SetTarget::Shared => {
                if !self.saves.seen {
                    return Err(Error::Changed);
                }
            }
            SetTarget::Own { build, identity } => {
                if !self
                    .saves
                    .own
                    .iter()
                    .any(|set| set.build == *build && set.identity == *identity)
                {
                    return Err(Error::Changed);
                }
                extra.build = Some(self.own_build(build));
                extra.identity = Some(identity.clone());
            }
            SetTarget::Named(identity) => {
                let named = self
                    .saves
                    .named
                    .iter()
                    .find(|named| named.identity() == *identity)
                    .cloned()
                    .ok_or(Error::Changed)?;
                extra.named = Some(named);
            }
            SetTarget::Backup(identity) => {
                let backup = self
                    .saves
                    .backups
                    .iter()
                    .find(|backup| backup.identity() == *identity)
                    .cloned()
                    .ok_or(Error::Changed)?;
                extra.backup = Some(backup);
            }
        }
        Ok(extra)
    }

    fn copy_set(&mut self, target: &SetTarget) {
        let Some(card) = self.card_key(target) else {
            self.stale_sets();
            return;
        };
        let Ok(extra) = self.resolve_extra(target, &card) else {
            self.stale_sets();
            return;
        };
        self.saves.typing = None;
        self.saves.problems.remove(&card);
        self.begin_set_job(
            SaveAction::Copy(target.clone()),
            extra,
            Running {
                card: Some(card),
                label: "Copying…".to_owned(),
            },
        );
    }

    fn export_name(&self, target: &SetTarget) -> String {
        let label = match target {
            SetTarget::Shared => words::SHARED_SAVES.to_owned(),
            SetTarget::Own { build, .. } => {
                format!("{} saves", self.neutral_build_name(build))
            }
            SetTarget::Named(identity) => self
                .saves
                .named
                .iter()
                .find(|named| named.identity() == *identity)
                .map_or_else(|| "Saves".to_owned(), |named| named.name.clone()),
            SetTarget::Backup(identity) => self
                .saves
                .backups
                .iter()
                .find(|backup| backup.identity() == *identity)
                .map_or_else(|| "Saves".to_owned(), backup_set_label),
        };
        let seconds = (self.parts.clock)()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let date = crate::engine::saves::date(seconds);
        let date = date.split(' ').next().unwrap_or_default();
        format!("sixstar-saves-{}-{date}.zip", file_stem(&label))
    }

    fn export_set(&mut self, target: &SetTarget) {
        let Some(card) = self.card_key(target) else {
            self.stale_sets();
            return;
        };
        if self.resolve_extra(target, &card).is_err() {
            self.stale_sets();
            return;
        }
        let progress = match target {
            SetTarget::Shared => self.saves.shared_progress,
            SetTarget::Own { .. } | SetTarget::Named(_) | SetTarget::Backup(_) => true,
        };
        if !progress {
            self.saves
                .problems
                .insert(card, "No progress yet. Save in the game first.".to_owned());
            self.count_answer();
            return;
        }
        let name = self.export_name(target);
        self.saves.problems.remove(&card);
        self.saves.done.remove(&card);
        self.saves.typing = None;
        self.choose_for_saves(Pending::Export {
            target: target.clone(),
            card,
            name,
        });
    }

    fn start_set_export(&mut self, target: SetTarget, card: String, path: PathBuf, agreed: Agreed) {
        let Ok(mut extra) = self.resolve_extra(&target, &card) else {
            self.stale_sets();
            return;
        };
        extra.path = Some(path);
        extra.agreed = agreed;
        extra.target = Some(target.clone());
        extra.card_key = Some(card.clone());
        self.saves.typing = None;
        self.saves.problems.remove(&card);
        self.saves.done.remove(&card);
        self.begin_set_job(
            SaveAction::Export(target),
            extra,
            Running {
                card: Some(card),
                label: "Exporting…".to_owned(),
            },
        );
    }

    fn export_dialog(&mut self) {
        let Some(typing) = self.saves.typing.as_ref().filter(|typed| typed.export) else {
            return;
        };
        let (Some(target), Some(card), name) = (
            typing.target.clone(),
            typing.card.clone(),
            typing.name.clone(),
        ) else {
            return;
        };
        self.choose_for_saves(Pending::Export { target, card, name });
    }

    fn set_export_typed(&mut self, text: &str) {
        let Some(typing) = self.saves.typing.take() else {
            return;
        };
        if !typing.export {
            self.saves.typing = Some(typing);
            return;
        }
        let (Some(target), Some(card)) = (typing.target, typing.card) else {
            return;
        };
        if text.is_empty() || !self.current_saves() {
            return;
        }
        let path = self.typed_path(text);
        self.start_set_export(target, card, path, Agreed::Nothing);
    }

    fn import_dialog(&mut self, folder: bool) {
        self.saves.typing = None;
        self.saves.set_problem = None;
        self.choose_for_saves(Pending::Import { folder });
    }

    fn import_choose(&mut self) {
        let Some(typing) = self.saves.typing.as_ref().filter(|typed| !typed.export) else {
            return;
        };
        self.choose_for_saves(Pending::Import {
            folder: typing.folder,
        });
    }

    fn set_import_typed(&mut self, text: &str) {
        let Some(typing) = self.saves.typing.take() else {
            return;
        };
        if typing.export {
            self.saves.typing = Some(typing);
            return;
        }
        if text.is_empty() || !self.current_saves() {
            return;
        }
        let path = self.typed_path(text);
        self.start_set_import(path);
    }

    fn start_set_import(&mut self, path: PathBuf) {
        self.saves.typing = None;
        self.saves.set_problem = None;
        let extra = JobExtra {
            path: Some(path),
            ..JobExtra::default()
        };
        self.begin_set_job(
            SaveAction::Import,
            extra,
            Running {
                card: None,
                label: "Importing…".to_owned(),
            },
        );
    }

    fn rename_start(&mut self, target: &SetTarget) {
        let SetTarget::Named(identity) = target else {
            self.stale_sets();
            return;
        };
        let Some(named) = self
            .saves
            .named
            .iter()
            .find(|named| named.identity() == *identity)
            .cloned()
        else {
            self.stale_sets();
            return;
        };
        let key = named_key(&named);
        self.saves.typing = None;
        self.saves.problems.remove(&key);
        self.saves.naming = Some(Naming {
            receipt: identity.clone(),
            key,
            mode: 2,
        });
    }

    fn rename_set(&mut self, target: &SetTarget, name: &str) {
        let SetTarget::Named(identity) = target else {
            self.stale_sets();
            return;
        };
        let Some(named) = self
            .saves
            .named
            .iter()
            .find(|named| named.identity() == *identity)
            .cloned()
        else {
            self.saves.naming = None;
            self.stale_sets();
            return;
        };
        let key = named_key(&named);
        if !crate::engine::saves::has_visible_name(name) {
            self.saves.problems.insert(key, "Enter a name.".to_owned());
            self.count_answer();
            return;
        }
        let extra = JobExtra {
            named: Some(named),
            target: Some(target.clone()),
            card_key: Some(key.clone()),
            ..JobExtra::default()
        };
        self.saves.typing = None;
        self.saves.problems.remove(&key);
        self.begin_set_job(
            SaveAction::Rename(target.clone(), name.to_owned()),
            extra,
            Running {
                card: Some(key),
                label: "Renaming…".to_owned(),
            },
        );
    }

    fn cancel_naming(&mut self, target: &SetTarget) {
        let SetTarget::Named(identity) = target else {
            return;
        };
        let by_naming = self
            .saves
            .naming
            .as_ref()
            .filter(|naming| naming.receipt == *identity)
            .map(|naming| naming.key.clone());
        if let Some(key) = by_naming {
            self.saves.naming = None;
            self.saves.problems.remove(&key);
            return;
        }
        if let Some(named) = self
            .saves
            .named
            .iter()
            .find(|named| named.identity() == *identity)
        {
            let key = named_key(named);
            self.saves.problems.remove(&key);
        }
    }

    fn name_edited(&mut self, target: &SetTarget) {
        let SetTarget::Named(identity) = target else {
            return;
        };
        let key = self
            .saves
            .named
            .iter()
            .find(|named| named.identity() == *identity)
            .map(named_key)
            .or_else(|| {
                self.saves
                    .naming
                    .as_ref()
                    .filter(|naming| naming.receipt == *identity)
                    .map(|naming| naming.key.clone())
            });
        if let Some(key) = key {
            self.saves.problems.remove(&key);
        }
    }

    fn delete_set(&mut self, target: &SetTarget) {
        let Some((card, text)) = self.delete_question(target) else {
            self.stale_sets();
            return;
        };
        self.saves.typing = None;
        self.saves.problems.remove(&card);
        self.saves.question = Some(Ask {
            kind: AskKind::Delete,
            target: target.clone(),
            card,
            text,
            risky_text: "DELETE".to_owned(),
            risky_name: "Delete".to_owned(),
        });
    }

    fn use_set(&mut self, target: &SetTarget) {
        let SetTarget::Named(identity) = target else {
            self.stale_sets();
            return;
        };
        let Some(named) = self
            .saves
            .named
            .iter()
            .find(|named| named.identity() == *identity)
            .cloned()
        else {
            self.stale_sets();
            return;
        };
        let destination = if self.screen.saves.private {
            Destination::Own
        } else {
            Destination::Shared
        };
        let card = named_key(&named);
        self.saves.typing = None;
        self.saves.problems.remove(&card);
        if self.destination_progress(destination) {
            self.ask_use(&named, destination);
            return;
        }
        let extra = JobExtra {
            named: Some(named),
            target: Some(target.clone()),
            card_key: Some(card.clone()),
            ..JobExtra::default()
        };
        self.begin_set_job(
            SaveAction::Use(target.clone()),
            extra,
            Running {
                card: Some(card),
                label: "Moving…".to_owned(),
            },
        );
    }

    fn ask_use(&mut self, named: &NamedSet, destination: Destination) {
        let card = named_key(named);
        let label = self.destination_label(destination);
        let text = format!(
            "Use {} for {label}? {label} are backed up first, then replaced. This set takes their \
             place and leaves the list.",
            named.name
        );
        self.saves.question = Some(Ask {
            kind: AskKind::Use,
            target: SetTarget::Named(named.identity()),
            card,
            text,
            risky_text: "USE".to_owned(),
            risky_name: "Use".to_owned(),
        });
    }

    fn ask_replace(&mut self, target: SetTarget, card: &str, path: PathBuf, file: FileSeen) {
        let shown = shown_path(&resolve(&path), self.parts.home.as_deref());
        self.saves.question = Some(Ask {
            kind: AskKind::ReplaceExport { path, file },
            target,
            card: card.to_owned(),
            text: format!("Replace {shown}? This overwrites the file there and can't be undone."),
            risky_text: "REPLACE".to_owned(),
            risky_name: "Replace".to_owned(),
        });
    }

    fn answer_question(&mut self, risky: bool) {
        let Some(ask) = self.saves.question.take() else {
            return;
        };
        if !risky {
            return;
        }
        let ready = matches!(
            self.screen.saves.state,
            SaveState::Ready | SaveState::Missing
        );
        if !ready || !self.current_saves() {
            return;
        }
        self.saves.notice = None;
        self.screen.saves.notice = None;
        match ask.kind {
            AskKind::Delete => {
                let Some(card) = self.card_key(&ask.target) else {
                    self.stale_sets();
                    return;
                };
                let Ok(extra) = self.resolve_extra(&ask.target, &card) else {
                    self.stale_sets();
                    return;
                };
                self.saves.problems.remove(&card);
                self.begin_set_job(
                    SaveAction::Delete(ask.target),
                    extra,
                    Running {
                        card: Some(card),
                        label: "Deleting…".to_owned(),
                    },
                );
            }
            AskKind::Use => {
                let SetTarget::Named(identity) = &ask.target else {
                    return;
                };
                let Some(named) = self
                    .saves
                    .named
                    .iter()
                    .find(|named| named.identity() == *identity)
                    .cloned()
                else {
                    self.stale_sets();
                    return;
                };
                let card = ask.card;
                let extra = JobExtra {
                    named: Some(named),
                    target: Some(ask.target.clone()),
                    card_key: Some(card.clone()),
                    confirmed: true,
                    ..JobExtra::default()
                };
                self.saves.problems.remove(&card);
                self.begin_set_job(
                    SaveAction::Use(ask.target),
                    extra,
                    Running {
                        card: Some(card),
                        label: "Moving…".to_owned(),
                    },
                );
            }
            AskKind::ReplaceExport { path, file } => {
                self.start_set_export(ask.target, ask.card, path, Agreed::File(file));
            }
        }
    }

    fn origin_phrase(&self, named: &NamedSet, now: SystemTime) -> String {
        let when = words::ago(UNIX_EPOCH + Duration::from_secs(named.seconds), now);
        let when = lower_first(&when);
        match named.source {
            NamedSource::Copy => match &named.origin {
                Some(from) => format!("Copied from {from}, {when}"),
                None => format!("Copied, {when}"),
            },
            NamedSource::Import => format!("Imported {when}"),
        }
    }

    fn last_play(&self, build: &str, now: SystemTime) -> String {
        let ago = |backup: &Backup| lower_first(&words::ago(made_at(backup), now));
        let id = (!build.is_empty()).then_some(build);
        let newest = self
            .saves
            .backups
            .iter()
            .find(|backup| backup.private && backup.build.id.as_deref() == id);
        match newest {
            Some(backup) if backup.kind == Kind::AfterGame => {
                format!("last played {}", ago(backup))
            }
            Some(backup) => format!("last backed up {}", ago(backup)),
            None => "no play recorded".to_owned(),
        }
    }

    fn delete_question(&self, target: &SetTarget) -> Option<(String, String)> {
        let now = (self.parts.clock)();
        match target {
            SetTarget::Named(identity) => {
                let named = self
                    .saves
                    .named
                    .iter()
                    .find(|named| named.identity() == *identity)?;
                let key = named_key(named);
                let size = crate::ui::saves::size(named.bytes);
                let made = lower_first(&self.origin_phrase(named, now));
                let text = format!(
                    "Delete {}? It holds {size} and was {made}. This can't be undone.",
                    named.name
                );
                Some((key, text))
            }
            SetTarget::Backup(identity) => {
                let backup = self
                    .saves
                    .backups
                    .iter()
                    .find(|backup| backup.identity() == *identity)?;
                let key = format!("backup:{}", backup.identity());
                let set = backup_set_label(backup);
                let size = crate::ui::saves::size(backup.bytes);
                let text = format!(
                    "Delete this backup of {set}? Made {}, on {}. It holds {size}. This can't be \
                     undone.",
                    lower_first(&words::ago(made_at(backup), now)),
                    backup.date()
                );
                Some((key, text))
            }
            SetTarget::Own { build, identity } => {
                let own = self
                    .saves
                    .own
                    .iter()
                    .find(|set| set.build == *build && set.identity == *identity)?;
                let key = format!("own:{build}");
                let label = if build.is_empty() {
                    words::OFFICIAL_BUILD.to_owned()
                } else {
                    self.saves_build_label(Some(build))
                };
                let title = format!("{label} saves");
                let size = crate::ui::saves::size(own.bytes);
                let last = self.last_play(build, now);
                let text = format!(
                    "Delete {title}? It holds {size}, {last}. This can't be undone. {label} will play \
                     the shared saves again."
                );
                Some((key, text))
            }
            SetTarget::Shared => None,
        }
    }

    /// The backups as their rows show them now.
    pub(super) fn backup_rows(&self) -> Vec<BackupRow> {
        let now = (self.parts.clock)();
        let made: Vec<_> = self
            .saves
            .backups
            .iter()
            .map(|backup| (made_at(backup), backup.date()))
            .collect();
        self.saves
            .backups
            .iter()
            .zip(words::told_apart(&made, now))
            .map(|(backup, ago)| {
                let mut row = row(backup, ago);
                let key = format!("backup:{}", row.id);
                if let Some(running) = &self.saves.work
                    && running.card.as_deref() == Some(key.as_str())
                {
                    row.work.clone_from(&running.label);
                }
                if let Some(problem) = self.saves.problems.get(&key) {
                    row.problem.clone_from(problem);
                }
                if let Some(done) = self.saves.done.get(&key) {
                    row.done.clone_from(done);
                }
                row
            })
            .collect()
    }

    pub(super) fn rebuild_saves_page(&mut self) {
        let now = (self.parts.clock)();
        let rows = self.backup_rows();
        let current_own = self
            .data_folder()
            .and_then(|data| builds::saves_build_id(&self.more, &data))
            .unwrap_or_default();
        let work_for = |key: &str| -> String {
            match &self.saves.work {
                Some(running) if running.card.as_deref() == Some(key) => running.label.clone(),
                _ => String::new(),
            }
        };
        let mut cards: Vec<SetCard> = Vec::new();
        if self.saves.seen {
            let in_play = !self.screen.saves.private;
            let second = if self.saves.shared_progress {
                crate::ui::saves::size(self.saves.shared_bytes)
            } else {
                NO_SAVES.to_owned()
            };
            cards.push(SetCard {
                key: "shared".to_owned(),
                receipt: "shared".to_owned(),
                title: words::SHARED_SAVES.to_owned(),
                second,
                in_play,
                progress: self.saves.shared_progress,
                work: work_for("shared"),
                copy: true,
                export: true,
                problem: self
                    .saves
                    .problems
                    .get("shared")
                    .cloned()
                    .unwrap_or_default(),
                done: self.saves.done.get("shared").cloned().unwrap_or_default(),
                ..SetCard::default()
            });
            for set in &self.saves.own {
                let build = set.build.as_str();
                let label = if build.is_empty() {
                    words::OFFICIAL_BUILD.to_owned()
                } else {
                    self.saves_build_label(Some(build))
                };
                let key = format!("own:{build}");
                let in_play = self.screen.saves.private && current_own == build;
                let second = if set.progress {
                    crate::ui::saves::size(set.bytes)
                } else {
                    NO_SAVES.to_owned()
                };
                cards.push(SetCard {
                    key: key.clone(),
                    receipt: format!("own:{build}:{}", set.identity),
                    title: format!("{label} saves"),
                    second,
                    in_play,
                    progress: set.progress,
                    work: work_for(&key),
                    copy: true,
                    export: true,
                    delete: true,
                    problem: self.saves.problems.get(&key).cloned().unwrap_or_default(),
                    done: self.saves.done.get(&key).cloned().unwrap_or_default(),
                    ..SetCard::default()
                });
            }
            for named in &self.saves.named {
                let key = named_key(named);
                let identity = named.identity();
                let receipt = format!("named:{identity}");
                let phrase = self.origin_phrase(named, now);
                let second = format!("{}  /  {phrase}", crate::ui::saves::size(named.bytes));
                // The box belongs to this very record; one whose record changed closes it.
                let mode = self
                    .saves
                    .naming
                    .as_ref()
                    .filter(|naming| naming.receipt == identity && naming.key == key)
                    .map_or(0, |naming| naming.mode);
                let bad = self.saves.problems.get(&key).cloned().unwrap_or_default();
                let (rename_problem, problem) = if mode != 0 {
                    (bad, String::new())
                } else {
                    (String::new(), bad)
                };
                cards.push(SetCard {
                    key: key.clone(),
                    receipt,
                    title: named.name.clone(),
                    second,
                    in_play: false,
                    progress: true,
                    work: work_for(&key),
                    naming: mode,
                    rename_problem,
                    copy: true,
                    rename: true,
                    export: true,
                    delete: true,
                    use_right: true,
                    problem,
                    done: self.saves.done.get(&key).cloned().unwrap_or_default(),
                });
            }
        }
        let mut keys: BTreeSet<String> = cards.iter().map(|card| card.key.clone()).collect();
        keys.extend(rows.iter().map(|row| format!("backup:{}", row.id)));
        let mut lifted = None;
        self.saves.problems.retain(|key, sentence| {
            if keys.contains(key) {
                true
            } else {
                if lifted.is_none() {
                    lifted = Some(sentence.clone());
                }
                false
            }
        });
        self.saves.done.retain(|key, _| keys.contains(key));
        if self.saves.naming.as_ref().is_some_and(|naming| {
            !cards
                .iter()
                .any(|card| card.key == naming.key && card.naming != 0)
        }) {
            self.saves.naming = None;
        }
        self.screen.saves.rows = rows;
        self.screen.saves.sets = cards;
        self.screen.saves.set_work = match &self.saves.work {
            Some(running) if running.card.is_none() => running.label.clone().into(),
            _ => Box::default(),
        };
        self.screen.saves.set_problem = self.saves.set_problem.clone().unwrap_or_default().into();
        self.screen.saves.typing = self.saves.typing.as_ref().map(|typed| {
            Box::new(PathTyping {
                export: typed.export,
                why: typed.why.clone(),
            })
        });
        self.screen.saves.question = self.saves.question.as_ref().map(|ask| {
            Box::new(SaveQuestion {
                text: ask.text.clone(),
                risky_text: ask.risky_text.clone(),
                risky_name: ask.risky_name.clone(),
                card: ask.card.clone(),
            })
        });
        self.screen.saves.seen = self.saves.seen;
        self.screen.saves.choosing = self.saves.choice.is_some();
        self.screen.saves.open.clone_from(&self.saves.open);
        self.screen.saves.open_serial = self.saves.open_serial;
        if let Some(sentence) = lifted
            && self.screen.saves.notice.is_none()
            && self.saves.notice.is_none()
        {
            self.saves.notice = Some(sentence.clone());
            self.screen.saves.notice = Some(sentence);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::refusal;
    use crate::engine::saves::{Error, Interrupted, SetError, SourceProblem};
    use crate::ui::SetTarget;

    #[test]
    fn a_decided_restore_keeps_its_sentence_through_a_wrapped_failure() {
        let folder = Path::new("/store/named/1/files");
        let target = SetTarget::Named("one".into());
        let rolled = SetError::Saves(Error::interrupted_after(
            Error::File(std::io::Error::from(std::io::ErrorKind::StorageFull)),
            Interrupted::RolledBack,
        ));
        let sentence = refusal(&rolled, Some(folder), Some(&target), None);
        assert!(sentence.contains("previous saves are back"), "{sentence}");
        assert!(!sentence.contains(folder.to_str().unwrap()), "{sentence}");
        let cleaned = SetError::Saves(Error::interrupted_after(
            Error::File(std::io::Error::other("held")),
            Interrupted::Cleanup,
        ));
        let sentence = refusal(&cleaned, Some(folder), Some(&target), None);
        assert!(sentence.contains("Cleanup is pending"), "{sentence}");
        assert!(!sentence.contains(folder.to_str().unwrap()), "{sentence}");
    }

    #[test]
    fn source_refusals_name_the_path_and_the_other_drive() {
        let path = Path::new("/home/person/save-set");
        let sentence = refusal(
            &SetError::Source {
                path: path.to_owned(),
                problem: SourceProblem::OtherDrive,
            },
            None,
            None,
            Some(Path::new("/home/person")),
        );
        assert!(sentence.contains("~/save-set"), "{sentence}");
        assert!(sentence.contains("another drive"), "{sentence}");
    }
}
