//! Whether SixStar holds a story save that lies in another port's folder.

use std::path::Path;

use super::tree::{Disk, Tree};
use super::{Backup, NamedSet, Result, Saves, stored_id};

/// Every set and backup of one title, read whole.
pub(crate) struct Held(Vec<Tree>);

impl Saves {
    /// # Errors
    ///
    /// Refuses while a game runs, when recovery cannot finish, and when a set or a backup cannot be
    /// read without links.
    pub(crate) fn held(&self) -> Result<Held> {
        let _held = self.enter()?;
        self.recover()?;
        let mut roots = vec![self.shared().title()];
        let sets = self.base().join("sets");
        if self.disk.missing(&sets)?.is_none() {
            let title = format!("{:08X}", self.id());
            let builds = self.disk.children(&sets)?.into_iter();
            roots.extend(
                builds
                    .filter(|root| stored_id(root).is_ok())
                    .map(|root| root.join(&title)),
            );
        }
        roots.extend(self.named_sets()?.iter().map(NamedSet::contents));
        roots.extend(self.backups()?.iter().map(Backup::contents));
        let mut trees = Vec::new();
        for root in roots {
            if self.disk.missing(&root)?.is_none() {
                trees.push(Tree::read(&self.disk, &root)?);
            }
        }
        Ok(Held(trees))
    }
}

impl Held {
    /// Whether one set or backup holds every file of the story slot folder `slot` under its name,
    /// and every file of the `storage` it was played with. What cannot be read is not held.
    pub(crate) fn holds(&self, slot: &Path, storage: Option<&Path>) -> bool {
        // A disk answers for what lies below its own folder alone.
        let read = |folder: &Path| Tree::read(&Disk::source(folder.parent()?).ok()?, folder).ok();
        let storage_files = storage.map_or_else(|| Some(Tree::default()), read);
        let (Some(slot_files), Some(storage_files)) = (read(slot), storage_files) else {
            return false;
        };
        self.0.iter().any(|set| {
            let holds = |files: &Tree, at: &Path| {
                let mut files = files.0.iter().filter(|(_, stamp)| stamp.is_some());
                files.all(|(name, stamp)| set.0.get(&at.join(name)) == Some(stamp))
            };
            holds(&storage_files, Path::new("storage"))
                && set.0.keys().any(|at| {
                    at.starts_with("saves")
                        && at.file_name() == slot.file_name()
                        && holds(&slot_files, at)
                })
        })
    }
}
