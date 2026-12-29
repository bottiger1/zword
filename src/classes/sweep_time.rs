//! The class model while a sweep runs, so that its workers resolve each
//! function's virtual calls from the pipeline output they hold.
//!
//! An export with the class layer used to resolve the calls after the
//! sweep, running the pipeline of every function with indirect calls a
//! second time only to read its SSA values. When `sweep-export` runs the
//! sweep and the export in one process, the model (always the one built
//! with the reference index, [`super::tools::prepared`]) is built before
//! the workers start; each worker then keeps, for the function it just
//! decompiled, what the export would compute from it:
//!
//! - the direct calls it makes and what it passes in them
//!   ([`super::propagate::Summary`]), which callers' parameter classes
//!   read;
//! - its virtual-call resolution with no parameter class from callers,
//!   and the parameters whose class it asked callers for.
//!
//! The export uses a kept resolution only for the graph it was made from,
//! with no type applied to the function's parameters, when no parameter it
//! asked about has a class from its callers; otherwise it resolves the
//! function as before. Nothing is stored: what is kept lives as long as the
//! process, and an export of an existing sweep in another process resolves
//! the calls as before.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use super::ClassModel;
use super::propagate::Summary;
use super::virtual_calls::{Memo, Resolution};
use crate::function_index::FunctionIndex;
use crate::lookup::OpenedImage;

/// A function's resolution as a sweep worker made it.
pub(crate) struct Kept {
    /// The graph artifact the pipeline read.
    pub graph: String,
    pub resolution: Arc<Resolution>,
    /// Parameters (1-based) whose class from callers the resolution asked
    /// for and did without.
    pub asked: BTreeSet<u32>,
}

/// The model of the binary a sweep of this process runs over, and what
/// its workers kept.
pub(crate) struct SweepClasses {
    pub binary_id: String,
    pub index: Arc<FunctionIndex>,
    pub model: Arc<ClassModel>,
    pub memo: Memo,
    kept: Mutex<HashMap<u64, Kept>>,
    summaries: Mutex<HashMap<u64, (String, Arc<Summary>)>>,
}

fn active_slot() -> &'static Mutex<Option<Arc<SweepClasses>>> {
    static ACTIVE: OnceLock<Mutex<Option<Arc<SweepClasses>>>> = OnceLock::new();
    ACTIVE.get_or_init(Default::default)
}

/// Build the class model of `binary_id` for a sweep this process runs and
/// exports with the class layer. A binary without classes, or one whose
/// model cannot be built, keeps nothing.
pub(crate) fn begin(
    root: &Path,
    binary_id: &str,
    open: &dyn Fn() -> anyhow::Result<(PathBuf, OpenedImage)>,
) {
    let mut session = crate::onecall::Session::new(root, binary_id, open);
    let cache = crate::onecall::IndexCache::default();
    session.cache = Some(&cache);
    // Every row shows the class layer or none does.
    session.budget = crate::onecall::Budget::unbounded();
    let Ok(Ok((index, model))) = super::tools::prepared(&session, false) else {
        return;
    };
    if model.is_empty() {
        return;
    }
    let memo = Memo::new(&model);
    *active_slot()
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(SweepClasses {
        binary_id: binary_id.to_ascii_lowercase(),
        index,
        model,
        memo,
        kept: Mutex::default(),
        summaries: Mutex::default(),
    }));
}

/// The sweep classes of `binary_id`, when a sweep of this process built
/// them.
pub(crate) fn active(binary_id: &str) -> Option<Arc<SweepClasses>> {
    active_slot()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .filter(|classes| classes.binary_id.eq_ignore_ascii_case(binary_id))
        .cloned()
}

impl SweepClasses {
    /// Whether `model` and `index` are the ones the workers used.
    pub(crate) fn same_inputs(&self, model: &ClassModel, index: &FunctionIndex) -> bool {
        std::ptr::eq(model, &*self.model) && index.index_id() == self.index.index_id()
    }

    pub(crate) fn keep(&self, entry: u64, graph: &str, summary: Summary, kept: Option<Kept>) {
        self.summaries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(entry, (graph.to_owned(), Arc::new(summary)));
        if let Some(kept) = kept {
            self.kept
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .insert(entry, kept);
        }
    }

    /// The kept resolution of the function at `entry` made from `graph`.
    pub(crate) fn resolution(
        &self,
        entry: u64,
        graph: &str,
    ) -> Option<(Arc<Resolution>, Vec<u32>)> {
        let kept = self.kept.lock().unwrap_or_else(|error| error.into_inner());
        let kept = kept.get(&entry).filter(|kept| kept.graph == graph)?;
        Some((
            kept.resolution.clone(),
            kept.asked.iter().copied().collect(),
        ))
    }

    /// The kept summary of the function at `entry`, and the graph it was
    /// made from.
    pub(crate) fn summary(&self, entry: u64) -> Option<(String, Arc<Summary>)> {
        self.summaries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&entry)
            .cloned()
    }
}
