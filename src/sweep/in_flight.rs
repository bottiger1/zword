//! Which candidates are being analyzed right now, kept on disk so that a
//! candidate whose analysis ends the process is recorded as failed instead
//! of being analyzed again.
//!
//! Isolation turns a panic into a failed row, but some failures cannot be
//! caught in the process: a stack overflow aborts it, and so does an
//! allocation failure or a fault in the operating system's code. Without a
//! record, the candidate stays pending, and every resumed sweep claims it
//! first and dies on it again.
//!
//! Each analysis therefore marks its candidate in a journal file before it
//! starts and clears the mark when it ends, whatever it returned. A journal
//! file belongs to one analysis at a time and is locked by its process for
//! as long as the process holds it, so the operating system releases the
//! lock when the process dies. A later runner of the same sweep finds the
//! journal files it can lock, which no live process holds, and reads the
//! candidates still marked in them:
//! - a dead process that had one candidate marked ended during that
//!   candidate's analysis: the candidate is recorded as failed with
//!   [`ABORTED_DIAGNOSTIC_PREFIX`] and is not analyzed;
//! - a dead process that had several marked (its workers analyze several
//!   candidates at once) cannot say which one ended it. Each of them is
//!   analyzed again alone, with no other analysis of this process running,
//!   so that a candidate that ends the process again is then the only one
//!   marked, and the others are recorded as their analysis says.
//!
//! The row is published as every other row is, under its claim, so the
//! durable-store rules are unchanged: until the row is published the
//! journal file stays, and a later runner removes it once the row is there.
//!
//! The marks are written without a sync: they guard against the process
//! dying, not the machine, and the operating system keeps what a dead
//! process wrote. A process killed from outside while it analyzes (an
//! interrupt, `kill`) cannot be told apart from one its analysis ended, so
//! the candidates in flight at that moment are treated the same way; the
//! diagnostic says the process ended during the analysis, not why.
//!
//! [`supervise`] runs a whole sweep in child processes and starts it again
//! when a child ends during an analysis, so that one candidate that ends
//! its process does not end the sweep.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};

use anyhow::Result;

use crate::sweep::SweepResultStatus;
use crate::sweep_results::ABORTED_DIAGNOSTIC_PREFIX;

/// Name prefix of a journal file in the sweep's `claims` directory.
const PREFIX: &str = "inflight-";
/// Name suffix of a journal file: not `.lock`, so that nothing that tidies
/// the claim files takes a journal for one.
const SUFFIX: &str = ".journal";
/// Name prefix of a journal file before it is locked and renamed into place.
const STAGING_PREFIX: &str = "staging-inflight-";
/// Bytes of one mark: the candidate index plus one, little-endian; zero
/// when no analysis runs.
const MARK_BYTES: usize = 8;
/// Times [`supervise`] starts a sweep again at most.
pub const MAX_SWEEP_RESTARTS: u32 = 64;
/// Set in the environment of a sweep process that [`supervise`] started,
/// to the number of earlier starts; such a process does not supervise.
pub const SWEEP_CHILD_ENV: &str = "ZWORD_SWEEP_CHILD";

static NEXT_JOURNAL: AtomicU64 = AtomicU64::new(0);

/// The part of a journal file's name that is the same for every journal
/// of this process and differs between processes, even when the operating
/// system gives a later process the same ID.
fn process_token() -> &'static str {
    static TOKEN: OnceLock<String> = OnceLock::new();
    TOKEN.get_or_init(|| {
        format!(
            "{}.{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        )
    })
}

/// The process token in a journal file's name.
fn token_of(name: &str) -> Option<&str> {
    let rest = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    Some(rest.rsplit_once('-')?.0)
}

/// The diagnostic of the failed row of a candidate whose analysis was
/// running when its process ended.
pub(crate) fn aborted_diagnostic() -> String {
    format!(
        "{ABORTED_DIAGNOSTIC_PREFIX}analysis aborted the process: the sweep process ended while \
         this candidate was being analyzed (a stack overflow, an abort, or the process being \
         killed), so it is not analyzed again"
    )
}

/// One locked journal file.
struct Journal {
    file: File,
    path: PathBuf,
}

impl Journal {
    /// Create a journal file and lock it before it gets a name a recovering
    /// runner looks at, so that no runner can mistake it for a dead one.
    fn create(claims: &Path) -> Option<Self> {
        let unique = format!(
            "{}-{}",
            process_token(),
            NEXT_JOURNAL.fetch_add(1, Ordering::Relaxed)
        );
        let staging = claims.join(format!("{STAGING_PREFIX}{unique}{SUFFIX}"));
        let path = claims.join(format!("{PREFIX}{unique}{SUFFIX}"));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&staging)
            .ok()?;
        if file.try_lock().is_err() || fs::rename(&staging, &path).is_err() {
            drop(file);
            let _ = fs::remove_file(&staging);
            return None;
        }
        Some(Self { file, path })
    }

    fn write(&self, mark: u64) -> bool {
        write_at(&self.file, &mark.to_le_bytes()).is_ok()
    }

    fn remove(self) {
        // Windows cannot remove a name whose file is open elsewhere without
        // sharing; this process opened it with sharing, so either order
        // works there, and Unix removes it before the lock is released.
        let _ = fs::remove_file(&self.path);
        self.release();
    }

    /// Give the lock up. Closing the file alone would not while a child
    /// process that is being started has a copy of it.
    fn release(self) {
        let _ = self.file.unlock();
    }
}

#[cfg(unix)]
fn write_at(file: &File, bytes: &[u8]) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, bytes, 0)
}

#[cfg(windows)]
fn write_at(file: &File, mut bytes: &[u8]) -> std::io::Result<()> {
    let mut offset = 0;
    while !bytes.is_empty() {
        let written = std::os::windows::fs::FileExt::seek_write(file, bytes, offset)?;
        if written == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        bytes = &bytes[written..];
        offset += written as u64;
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn write_at(mut file: &File, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    file.seek(SeekFrom::Start(0))?;
    file.write_all(bytes)
}

/// The candidate a journal file marks, if any.
fn read_mark(mut file: &File) -> Option<usize> {
    let mut bytes = [0_u8; MARK_BYTES];
    file.read_exact(&mut bytes).ok()?;
    let mark = u64::from_le_bytes(bytes);
    usize::try_from(mark.checked_sub(1)?).ok()
}

/// The journal files in `claims` that no live process holds, locked by
/// this process, with the candidate each marks.
fn dead_journals(claims: &Path) -> std::io::Result<Vec<(Journal, Option<usize>)>> {
    let entries = match fs::read_dir(claims) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut dead = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with(PREFIX) || !name.ends_with(SUFFIX) {
            continue;
        }
        let path = entry.path();
        let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) else {
            continue;
        };
        match file.try_lock() {
            Ok(()) => {}
            // A live process holds it, this one included.
            Err(TryLockError::WouldBlock) => continue,
            Err(TryLockError::Error(_)) => continue,
        }
        let mark = read_mark(&file);
        dead.push((Journal { file, path }, mark));
    }
    Ok(dead)
}

/// The in-flight journal of one sweep runner.
pub(crate) struct InFlight {
    claims: PathBuf,
    /// Journal files of this process with no analysis running.
    idle: Mutex<Vec<Journal>>,
    /// Candidates whose analysis ended an earlier process of this sweep.
    aborted: Mutex<BTreeSet<usize>>,
    /// Candidates being analyzed, among others, when an earlier process of
    /// this sweep ended: each is analyzed alone.
    suspects: Mutex<BTreeSet<usize>>,
    /// Held shared by every analysis and exclusively by a suspect's.
    alone: RwLock<()>,
}

impl InFlight {
    pub(crate) fn new(claims: PathBuf) -> Self {
        Self {
            claims,
            idle: Mutex::new(Vec::new()),
            aborted: Mutex::new(BTreeSet::new()),
            suspects: Mutex::new(BTreeSet::new()),
            alone: RwLock::new(()),
        }
    }

    /// Whether the candidate at `index` was being analyzed, and no other
    /// candidate was, when an earlier process of this sweep ended.
    pub(crate) fn aborted(&self, index: usize) -> bool {
        self.aborted
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains(&index)
    }

    fn suspect(&self, index: usize) -> bool {
        self.suspects
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains(&index)
    }

    /// Mark `index` as being analyzed until the returned guard is dropped.
    /// A suspect waits until no other analysis of this process runs and
    /// keeps the others waiting until it ends. When no journal file can be
    /// written the analysis runs unrecorded, as it did before journals
    /// existed.
    pub(crate) fn begin(&self, index: usize) -> Mark<'_> {
        let alone = if self.suspect(index) {
            Alone::Exclusive(
                self.alone
                    .write()
                    .unwrap_or_else(|error| error.into_inner()),
            )
        } else {
            Alone::Shared(self.alone.read().unwrap_or_else(|error| error.into_inner()))
        };
        let journal = self
            .idle
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .pop()
            .or_else(|| Journal::create(&self.claims))
            .and_then(|journal| {
                if journal.write(index as u64 + 1) {
                    Some(journal)
                } else {
                    journal.remove();
                    None
                }
            });
        Mark {
            owner: self,
            journal,
            _alone: alone,
        }
    }

    /// Read the journals of dead processes. A candidate one still marks
    /// that has no row yet is recorded as aborted ([`Self::aborted`]) when
    /// its process marked no other candidate, and as a suspect otherwise;
    /// a journal that marks nothing, or a candidate that has its row, is
    /// removed. `statuses` gives every candidate's published status and is
    /// read only when some journal marks a candidate.
    pub(crate) fn recover(
        &self,
        statuses: impl FnOnce() -> Result<Vec<Option<SweepResultStatus>>>,
    ) -> Result<()> {
        let dead = dead_journals(&self.claims)?;
        if dead.iter().all(|(_, mark)| mark.is_none()) {
            for (journal, _) in dead {
                journal.remove();
            }
            return Ok(());
        }
        // Marked journals per process, counted before any is removed.
        let mut marked: BTreeMap<String, usize> = BTreeMap::new();
        for (journal, mark) in &dead {
            if mark.is_some() {
                let name = journal
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                *marked
                    .entry(token_of(&name).unwrap_or_default().to_owned())
                    .or_default() += 1;
            }
        }
        let statuses = statuses()?;
        let mut aborted = self
            .aborted
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut suspects = self
            .suspects
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for (journal, mark) in dead {
            match mark {
                Some(index) if statuses.get(index).is_some_and(Option::is_none) => {
                    let name = journal
                        .path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy();
                    let token = token_of(&name).unwrap_or_default();
                    if marked.get(token) == Some(&1) {
                        aborted.insert(index);
                    } else {
                        suspects.insert(index);
                    }
                    // Kept until the row is published; the lock is released.
                    journal.release();
                }
                _ => journal.remove(),
            }
        }
        // A candidate one process ended alone is not analyzed again.
        suspects.retain(|index| !aborted.contains(index));
        Ok(())
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        let idle = std::mem::take(
            self.idle
                .get_mut()
                .unwrap_or_else(|error| error.into_inner()),
        );
        for journal in idle {
            journal.remove();
        }
    }
}

/// The lock an analysis holds while it runs: shared, or alone for a
/// suspect. Only held, for its drop.
#[allow(dead_code)]
enum Alone<'a> {
    Shared(RwLockReadGuard<'a, ()>),
    Exclusive(RwLockWriteGuard<'a, ()>),
}

/// A candidate marked as being analyzed. Dropping it clears the mark.
pub(crate) struct Mark<'a> {
    owner: &'a InFlight,
    journal: Option<Journal>,
    _alone: Alone<'a>,
}

impl Drop for Mark<'_> {
    fn drop(&mut self) {
        let Some(journal) = self.journal.take() else {
            return;
        };
        if journal.write(0) {
            self.owner
                .idle
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(journal);
        } else {
            journal.remove();
        }
    }
}

/// Whether a sweep process ended the way an analysis that cannot be
/// isolated ends it: a fatal signal or exception raised by its own code.
/// An interrupt, a termination request or a kill from outside is not.
pub fn crashed(status: &ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal().is_some_and(|signal| {
            [
                libc::SIGABRT,
                libc::SIGSEGV,
                libc::SIGBUS,
                libc::SIGILL,
                libc::SIGFPE,
                libc::SIGTRAP,
                libc::SIGSYS,
            ]
            .contains(&signal)
        })
    }
    #[cfg(windows)]
    {
        // Stack overflow, fail-fast (what `abort` raises), access violation,
        // illegal instruction, and the C runtime's `abort` exit code.
        status.code().is_some_and(|code| {
            [0xC000_00FD_u32, 0xC000_0409, 0xC000_0005, 0xC000_001D, 3].contains(&(code as u32))
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = status;
        false
    }
}

/// The journal files of sweeps in the store at `root` that a dead process
/// left with a candidate marked.
pub fn dead_marks(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(binaries) = fs::read_dir(root.join("sweeps")) else {
        return found;
    };
    for binary in binaries.flatten() {
        let Ok(sweeps) = fs::read_dir(binary.path()) else {
            continue;
        };
        for sweep in sweeps.flatten() {
            let Ok(dead) = dead_journals(&sweep.path().join("claims")) else {
                continue;
            };
            for (journal, mark) in dead {
                if mark.is_some() {
                    found.push(journal.path.clone());
                }
                // Not only closed: a child being started may have a copy.
                journal.release();
            }
        }
    }
    found.sort();
    found
}

/// How a supervised sweep ended.
#[derive(Debug)]
pub struct Supervised {
    /// The last child's exit status.
    pub status: ExitStatus,
    /// How many times the sweep was started again.
    pub restarts: u32,
}

/// Run a whole sweep of the store at `root` in child processes. `start`
/// starts one and waits for it; it is given the number of earlier starts.
/// A child that crashed ([`crashed`]) with a candidate marked in a journal
/// file that no earlier child left is started again, so that the next one
/// records or isolates that candidate and goes on with the rest; at most
/// [`MAX_SWEEP_RESTARTS`] times. Every other end is returned as it is.
/// `restarted` is called before each new start with its number.
pub fn supervise(
    root: &Path,
    mut start: impl FnMut(u32) -> std::io::Result<ExitStatus>,
    mut restarted: impl FnMut(u32),
) -> std::io::Result<Supervised> {
    let mut seen: BTreeSet<PathBuf> = dead_marks(root).into_iter().collect();
    let mut restarts = 0;
    loop {
        let status = start(restarts)?;
        if status.success() || !crashed(&status) || restarts >= MAX_SWEEP_RESTARTS {
            return Ok(Supervised { status, restarts });
        }
        let mut new = false;
        for path in dead_marks(root) {
            new |= seen.insert(path);
        }
        if !new {
            return Ok(Supervised { status, restarts });
        }
        restarts += 1;
        restarted(restarts);
    }
}

/// Leave in `claims` what a process that died while analyzing the
/// candidates `indexes` leaves: a journal file that marks each, which no
/// process holds, all named as one process's.
#[cfg(test)]
pub(crate) fn leave_dead_journals(claims: &Path, indexes: &[usize]) {
    let token = format!("dead.{}", NEXT_JOURNAL.fetch_add(1, Ordering::Relaxed));
    for (n, index) in indexes.iter().enumerate() {
        let path = claims.join(format!("{PREFIX}{token}-{n}{SUFFIX}"));
        fs::write(path, (*index as u64 + 1).to_le_bytes()).expect("a journal file");
    }
}

/// The journal files in `claims`.
#[cfg(test)]
pub(crate) fn journal_files(claims: &Path) -> Vec<PathBuf> {
    fs::read_dir(claims)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    name.contains(PREFIX)
                })
                .map(|entry| entry.path())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "zword-in-flight-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn journals(directory: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(directory)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_finished_analysis_leaves_no_mark_and_no_file() {
        let directory = scratch("finished");
        let in_flight = InFlight::new(directory.clone());
        drop(in_flight.begin(3));
        let other = InFlight::new(directory.clone());
        other
            .recover(|| panic!("no journal marks a candidate"))
            .unwrap();
        assert!(!other.aborted(3));
        drop(in_flight);
        assert!(
            journals(&directory).is_empty(),
            "{:?}",
            journals(&directory)
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_live_journal_is_not_recovered() {
        let directory = scratch("live");
        let in_flight = InFlight::new(directory.clone());
        let mark = in_flight.begin(5);
        let other = InFlight::new(directory.clone());
        other
            .recover(|| panic!("a live journal is not read"))
            .unwrap();
        assert!(!other.aborted(5));
        assert!(dead_marks_in(&directory).is_empty());
        drop(mark);
        drop(in_flight);
        fs::remove_dir_all(directory).unwrap();
    }

    fn dead_marks_in(claims: &Path) -> Vec<PathBuf> {
        dead_journals(claims)
            .unwrap()
            .into_iter()
            .filter(|(_, mark)| mark.is_some())
            .map(|(journal, _)| journal.path)
            .collect()
    }

    #[test]
    fn a_dead_mark_is_aborted_until_its_row_is_published() {
        let directory = scratch("dead");
        leave_dead_journals(&directory, &[2]);
        assert_eq!(journals(&directory).len(), 1);

        let second = InFlight::new(directory.clone());
        second.recover(|| Ok(vec![None; 4])).unwrap();
        assert!(second.aborted(2));
        assert!(!second.aborted(1));
        assert!(!second.suspect(2));
        // Kept until the row is there.
        assert_eq!(journals(&directory).len(), 1);
        drop(second);

        let third = InFlight::new(directory.clone());
        let mut statuses = vec![None; 4];
        statuses[2] = Some(SweepResultStatus::Failed);
        third.recover(|| Ok(statuses)).unwrap();
        assert!(!third.aborted(2));
        assert!(
            journals(&directory).is_empty(),
            "{:?}",
            journals(&directory)
        );
        fs::remove_dir_all(directory).unwrap();
    }

    /// Looking for dead marks holds no lock afterwards, also while this
    /// process starts children, which have a copy of every open file until
    /// they run their program.
    #[cfg(unix)]
    #[test]
    fn a_dead_mark_that_was_looked_at_is_free_while_children_start() {
        // In a process of its own: the children would also keep the locks
        // other tests of this one hold.
        const ALONE: &str = "ZWORD_TEST_LOOKED_AT_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let test = "a_dead_mark_that_was_looked_at_is_free_while_children_start";
            let module = module_path!().split_once("::").unwrap().1;
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .arg(format!("{module}::{test}"))
                .args(["--exact", "--nocapture"])
                .env(ALONE, "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success(), "{said}");
            assert!(said.contains("1 passed"), "{said}");
            return;
        }
        let root = scratch("looked-at");
        let claims = root.join("sweeps/binary/sweep/claims");
        fs::create_dir_all(&claims).unwrap();
        leave_dead_journals(&claims, &[5]);
        let done = std::sync::atomic::AtomicBool::new(false);
        let mut held = 0;
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    while !done.load(Ordering::Relaxed) {
                        let _ = std::process::Command::new("true").status();
                    }
                });
            }
            for _ in 0..3000 {
                assert!(dead_marks(&root).len() <= 1);
                let dead = dead_journals(&claims).unwrap();
                held += usize::from(dead.is_empty());
                for (journal, _) in dead {
                    journal.release();
                }
            }
            done.store(true, Ordering::Relaxed);
        });
        let _ = fs::remove_dir_all(&root);
        assert_eq!(held, 0);
    }

    #[test]
    fn marks_of_one_process_with_several_analyses_are_suspects() {
        let directory = scratch("suspects");
        leave_dead_journals(&directory, &[1, 3]);
        // A later process ended with 3 alone: 3 is the cause.
        leave_dead_journals(&directory, &[3]);
        let runner = InFlight::new(directory.clone());
        runner.recover(|| Ok(vec![None; 4])).unwrap();
        assert!(!runner.aborted(1) && runner.suspect(1));
        assert!(runner.aborted(3) && !runner.suspect(3));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_suspect_is_analyzed_alone() {
        let directory = scratch("alone");
        leave_dead_journals(&directory, &[1, 2]);
        let runner = InFlight::new(directory.clone());
        runner.recover(|| Ok(vec![None; 4])).unwrap();
        let other = runner.begin(0);
        let (started, finished) = (AtomicU64::new(0), AtomicU64::new(0));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let _mark = runner.begin(1);
                started.store(1, Ordering::SeqCst);
                // The analysis begun before it has ended.
                assert_eq!(finished.load(Ordering::SeqCst), 1);
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert_eq!(started.load(Ordering::SeqCst), 0);
            finished.store(1, Ordering::SeqCst);
            drop(other);
        });
        assert_eq!(started.load(Ordering::SeqCst), 1);
        drop(runner);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_mark_past_the_candidates_is_ignored_and_removed() {
        let directory = scratch("past");
        leave_dead_journals(&directory, &[9]);
        let second = InFlight::new(directory.clone());
        second.recover(|| Ok(vec![None; 4])).unwrap();
        assert!(!second.aborted(9));
        assert!(journals(&directory).is_empty());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn the_diagnostic_is_classified_as_an_abort() {
        assert_eq!(
            crate::sweep::SweepFailureKind::of_diagnostic(&aborted_diagnostic()),
            crate::sweep::SweepFailureKind::Aborted
        );
        assert!(aborted_diagnostic().contains("analysis aborted the process"));
    }

    #[test]
    fn journal_names_carry_the_process_token() {
        let directory = scratch("token");
        let journal = Journal::create(&directory).unwrap();
        let name = journal
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(token_of(&name), Some(process_token()));
        journal.remove();
        fs::remove_dir_all(directory).unwrap();
    }
}
