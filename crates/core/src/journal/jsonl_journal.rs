use std::borrow::Cow;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;
use serde_json::value::RawValue;

use super::{Journal, JournalAction, JournalEntry, Outstanding};
use crate::Result;
use crate::log::Log;
use crate::tweak::TweakSnapshot;

/// The journal as JSON Lines: a torn line can be skipped without losing the other 400, and the
/// file can be read with `type journal.jsonl` on a machine that will not boot into the UI.
pub struct JsonlJournal {
    path: PathBuf,
    log: Log,
    write: Mutex<()>,
}

/// The parts of a line that decide what is outstanding, borrowed from the file. The snapshot is
/// checked for being JSON but not taken apart: most of them were reverted long ago.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Step<'a> {
    #[serde(borrow)]
    tweak_id: Cow<'a, str>,
    action: JournalAction,
    #[serde(borrow, default)]
    snapshot: Option<&'a RawValue>,
}

impl JsonlJournal {
    pub fn new(path: impl Into<PathBuf>, log: Log) -> Self {
        let path = path.into();
        if let Some(folder) = path.parent() {
            // When this fails, so does the first write, which reports it.
            let _ = std::fs::create_dir_all(folder);
        }
        Self { path, log, write: Mutex::new(()) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read_file(&self) -> Result<Vec<u8>> {
        match std::fs::read(&self.path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            read => Ok(read?),
        }
    }

    /// `None` for a blank or unreadable line. A torn last line after a power loss is expected:
    /// say so and keep the rest, because the rest is how the machine gets un-broken.
    fn parse<'a, T: Deserialize<'a>>(&self, number: usize, line: &'a [u8]) -> Option<T> {
        if line.trim_ascii().is_empty() {
            return None;
        }
        serde_json::from_slice(line)
            .inspect_err(|e| {
                let path = self.path.display();
                self.log.warn(format!("journal: skipping unreadable line {} in {path}: {e}", number + 1));
            })
            .ok()
    }

    /// Another process may hold the file for the moment of its own write.
    fn open(&self) -> std::io::Result<File> {
        const SHARING_VIOLATION: i32 = 32;
        let mut tries = 0;
        loop {
            match OpenOptions::new().read(true).append(true).create(true).open(&self.path) {
                Err(e) if cfg!(windows) && e.raw_os_error() == Some(SHARING_VIOLATION) && tries < 20 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(25));
                }
                opened => return opened,
            }
        }
    }
}

fn lines(bytes: &[u8]) -> impl DoubleEndedIterator<Item = &[u8]> {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes).split(|&b| b == b'\n')
}

impl Journal for JsonlJournal {
    fn append(&self, entry: &JournalEntry) -> Result<()> {
        let mut line = Vec::with_capacity(512);
        line.push(b'\n');
        serde_json::to_writer(&mut line, entry)?;
        line.push(b'\n');

        let _turn = self.write.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = self.open()?;
        // After a torn line, start a new one: appended to the torn one, this entry would be lost
        // with it, and it may hold the only copy of a prior value.
        let mut last = *b"\n";
        if file.seek(SeekFrom::End(0))? > 0 {
            file.seek(SeekFrom::End(-1))?;
            file.read_exact(&mut last)?;
        }
        file.write_all(&line[usize::from(&last == b"\n")..])?;
        if entry.action == JournalAction::ApplyIntent {
            // The machine is about to change: the prior value has to survive a power cut.
            file.sync_data()?;
        }
        Ok(())
    }

    fn read_all(&self) -> Result<Vec<JournalEntry>> {
        let bytes = self.read_file()?;
        Ok(lines(&bytes).enumerate().filter_map(|(i, line)| self.parse(i, line)).collect())
    }

    fn read_last(&self, count: usize) -> Result<Vec<JournalEntry>> {
        let bytes = self.read_file()?;
        let mut entries: Vec<_> =
            lines(&bytes).rev().filter_map(|line| serde_json::from_slice(line).ok()).take(count).collect();
        entries.reverse();
        Ok(entries)
    }

    fn get_outstanding(&self) -> Result<Outstanding> {
        let bytes = self.read_file()?;
        // Every intent since the last revert, oldest first.
        let mut open: Vec<(Cow<str>, Vec<&RawValue>)> = Vec::new();
        for (i, line) in lines(&bytes).enumerate() {
            let Some(step) = self.parse::<Step>(i, line) else { continue };
            let at = open.iter().position(|(id, _)| id.eq_ignore_ascii_case(&step.tweak_id));
            match (step.action, step.snapshot, at) {
                (JournalAction::ApplyIntent, Some(snapshot), Some(at)) => open[at].1.push(snapshot),
                (JournalAction::ApplyIntent, Some(snapshot), None) => open.push((step.tweak_id, vec![snapshot])),
                (JournalAction::RevertCommitted, _, Some(at)) => {
                    open.remove(at);
                }
                // A failed apply may have changed something before it failed, and a failed revert
                // has not finished undoing it.
                _ => {}
            }
        }

        // The oldest snapshot counts: applying twice must still revert to the value the machine
        // had before this program ever touched it.
        let oldest = |(id, snapshots): (Cow<str>, Vec<&RawValue>)| {
            let snapshot = snapshots.iter().find_map(|s| serde_json::from_str::<TweakSnapshot>(s.get()).ok())?;
            Some((id.into_owned(), snapshot))
        };
        Ok(Outstanding(open.into_iter().filter_map(oldest).collect()))
    }
}
