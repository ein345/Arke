//! Preserve the existing file under its reserved name before transferring the incoming item.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::JobEnv;
use crate::shell::{
    FileOp, Found, ItemFailure, Landing, OpOutcome, OpProgress, PutBack, Seen, SettledOp,
    ShellError, Undo,
};
use arke_core::failure::FailReason;

impl JobEnv {
    fn file_matches(&self, path: &Path, seen: &Seen) -> Result<bool, ShellError> {
        let entry = self.fs.stat(path)?;
        Ok(entry.kind == arke_core::EntryKind::File
            && seen.is(&Found {
                is_dir: false,
                size: entry.size,
                modified: entry.modified,
            }))
    }

    fn rename_sibling(&self, from: &Path, to: &Path, elevated: bool) -> Result<(), ShellError> {
        if elevated {
            let op = FileOp::Rename {
                path: from.to_owned(),
                new_name: to
                    .file_name()
                    .ok_or(ShellError::Unsupported)?
                    .to_string_lossy()
                    .into_owned(),
            };
            let renamed =
                self.shell
                    .file_op_elevated(&SettledOp::plain(op), self.owner, &Arc::default())?;
            if renamed == OpOutcome::Cancelled {
                return Err(std::io::Error::from(ErrorKind::Interrupted).into());
            }
            Ok(())
        } else {
            self.shell.rename_without_replacing(from, to)
        }
    }

    pub(super) fn transfer_with_names(
        &self,
        plan: &SettledOp,
        progress: &Arc<OpProgress>,
        elevated: bool,
    ) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
        let run = |op: &SettledOp| {
            if elevated {
                (self.shell.file_op_elevated(op, self.owner, progress), None)
            } else {
                self.shell.file_op_settled(op, self.owner, progress)
            }
        };
        if !plan
            .items
            .iter()
            .any(|i| matches!(i.landing, Landing::RenameExisting { .. }))
        {
            return run(plan);
        }
        let mut ready = plan.clone();
        let mut backups = Vec::new();
        let changed = |path: &Path| ShellError::Items {
            failed: vec![ItemFailure::new(
                path.to_owned(),
                FailReason::NameTaken,
                String::new(),
            )],
        };
        let mut undo = None;
        let mut result = (|| {
            for item in &mut ready.items {
                let Landing::RenameExisting { backup, seen } = &item.landing else {
                    continue;
                };
                if progress.cancel.load(Ordering::Relaxed) {
                    return Ok(OpOutcome::Cancelled);
                }
                if !self.file_matches(&seen.path, seen)? {
                    return Err(changed(&seen.path));
                }
                let aside = item.folder.join(backup);
                self.rename_sibling(&seen.path, &aside, elevated)?;
                backups.push((seen.clone(), aside.clone()));
                if !self.file_matches(&aside, seen)? {
                    return Err(changed(&aside));
                }
                item.landing = Landing::Free;
            }
            if progress.cancel.load(Ordering::Relaxed) {
                return Ok(OpOutcome::Cancelled);
            }
            let (result, recorded) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&ready)))
                    .map_err(|_| super::job_crashed())?;
            undo = recorded;
            result
        })();

        let mut originals = Vec::new();
        for (seen, aside) in backups.into_iter().rev() {
            // On failure or cancellation the old file takes its original name back whenever
            // that slot is empty. A concurrent arrival is left alone by the non-replacing rename.
            if self
                .fs
                .stat(&seen.path)
                .is_err_and(|e| e.kind() == ErrorKind::NotFound)
            {
                if let Err(error) = self.rename_sibling(&aside, &seen.path, elevated) {
                    result = Err(error);
                } else if matches!(result, Ok(OpOutcome::Done)) {
                    result = Err(changed(&seen.path));
                }
            } else if let (Some(parent), Some(name)) = (seen.path.parent(), seen.path.file_name()) {
                originals.push(PutBack {
                    now: aside.to_string_lossy().into_owned(),
                    parent: parent.to_owned(),
                    name: name.to_string_lossy().into_owned(),
                });
            }
        }
        if !originals.is_empty() {
            undo = undo.map(|transfer| Undo::RestoreNames(Box::new(transfer), originals));
        }
        (result, undo)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::explorer::conflicts::{Choice, scan, settle};
    use std::fs;

    #[test]
    fn conflict_rename_existing_preserves_both_files_and_undo_restores_names() {
        crate::platform::sys::run_on_file_op_thread(|| {
            let temp = tempfile::tempdir().unwrap();
            let src = temp.path().join("source");
            let dst = temp.path().join("dest");
            fs::create_dir(&src).unwrap();
            fs::create_dir(&dst).unwrap();
            let incoming = src.join("a.txt");
            let old = dst.join("a.txt");
            fs::write(&incoming, b"incoming").unwrap();
            fs::write(&old, b"original").unwrap();
            let env = JobEnv {
                shell: Arc::new(crate::platform::SystemShell),
                fs: Arc::new(arke_core::RealFs),
                asks: flume::unbounded().0,
                owner: None,
                serialize: false,
                verify: false,
                external_copy: None,
            };
            let op = FileOp::Move {
                sources: vec![incoming.clone()],
                dest: dst.clone(),
            };
            let scan = scan(&*env.fs, &op, &false.into()).unwrap();
            let plan = settle(&scan, &[Choice::RenameExisting]).unwrap();
            let backup = dst.join("a (2).txt");
            fs::write(&backup, b"appeared late").unwrap();
            assert!(
                env.transfer_with_names(&plan, &Arc::default(), false)
                    .0
                    .is_err()
            );
            assert_eq!(fs::read(&old).unwrap(), b"original");
            assert_eq!(fs::read(&backup).unwrap(), b"appeared late");
            fs::remove_file(&backup).unwrap();
            let (result, undo) = env.transfer_with_names(&plan, &Arc::default(), false);
            assert_eq!(result.unwrap(), OpOutcome::Done);
            assert!(!incoming.exists());
            assert_eq!(fs::read(&old).unwrap(), b"incoming");
            assert_eq!(fs::read(&backup).unwrap(), b"original");
            assert_eq!(
                env.shell
                    .undo_tracked(&undo.unwrap(), None, &Arc::default())
                    .unwrap(),
                OpOutcome::Done
            );
            assert_eq!(fs::read(&incoming).unwrap(), b"incoming");
            assert_eq!(fs::read(&old).unwrap(), b"original");
            assert!(!backup.exists());

            // A later collision must also put back an earlier file that was already renamed.
            let source_b = src.join("b.txt");
            fs::write(&source_b, b"second new file").unwrap();
            fs::write(dst.join("b.txt"), b"second original").unwrap();
            let copy = FileOp::Copy { sources: vec![incoming.clone(), source_b], dest: dst.clone() };
            let scanned = crate::explorer::conflicts::scan(&*env.fs, &copy, &false.into()).unwrap();
            let copy = settle(&scanned, &[Choice::RenameExisting, Choice::RenameExisting]).unwrap();
            let occupied = dst.join("b (2).txt");
            fs::write(&occupied, b"unrelated").unwrap();
            assert!(env.transfer_with_names(&copy, &Arc::default(), false).0.is_err());
            assert_eq!(fs::read(&old).unwrap(), b"original");
            assert!(!backup.exists());
            assert_eq!(fs::read(&occupied).unwrap(), b"unrelated");
            fs::remove_file(occupied).unwrap();
            let (result, undo) = env.transfer_with_names(&copy, &Arc::default(), false);
            assert_eq!(result.unwrap(), OpOutcome::Done);
            assert!(matches!(undo, Some(Undo::RestoreNames(transfer, _)) if matches!(*transfer, Undo::Remove(_))));
            assert_eq!(fs::read(&old).unwrap(), b"incoming");
            assert_eq!(fs::read(&backup).unwrap(), b"original");
            assert_eq!(fs::read(&incoming).unwrap(), b"incoming");
        })
        .unwrap();
    }
}
