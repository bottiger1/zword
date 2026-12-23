//! Arguments of the `diff_binaries` tool (see `zword::bindiff`).

use anyhow::{Result, ensure};
use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;
use serde_json::{Value, json};
use zword::{bindiff, onecall};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DiffRequest {
    /// 64-digit binary ID of the old build. Provide old_binary_id or
    /// old_path, not both.
    pub old_binary_id: Option<String>,
    /// Local ELF, PE or thin Mach-O file of the old build under the
    /// server's import root; imported on first use.
    pub old_path: Option<String>,
    /// 64-digit binary ID of the new build. Provide new_binary_id or
    /// new_path, not both.
    pub new_binary_id: Option<String>,
    /// Local file of the new build under the server's import root.
    pub new_path: Option<String>,
    /// summary (default): counts and the ten least similar pairs. changed:
    /// matched pairs whose code differs, least similar first. same_code:
    /// matched pairs with the same code where some call or data reference
    /// names something the mapping of the builds does not place (a
    /// function with no pair, an unmapped place), so they need a look.
    /// identical: matched pairs with the same code and references that all
    /// correspond. added: functions
    /// only in the new build. removed: functions only in the old build.
    /// unmatched: groups of functions with several equally good
    /// candidates, never paired. pair: one matched pair named by function:
    /// changed blocks, calls, strings, constants and data places, and a
    /// pseudocode line diff. shifts: what the operand changes of the
    /// changed pairs have in common, one row per shift (a member offset,
    /// call slot, stack offset or immediate moved by the same amount) with
    /// how many pairs it explains. edits: the changed pairs that lost and
    /// gained the same calls, texts and names, one row per such set: often
    /// one change of a function that is compiled into all of them. A part of
    /// a function's own code (a
    /// .cold or .part. piece, or a PE chained unwind fragment) has no row
    /// of its own: its owner's row lists what differs in it, beside
    /// cold_part, and names the parts that differ in changed_parts. A
    /// changed row whose every differing operand is the slot of a virtual
    /// call says in explained_by which added virtual functions move those
    /// slots (likely, not proven). A value read from read-only memory that holds no pointer
    /// compares as a constant, not as data.
    pub view: Option<String>,
    /// For view pair: a function name, or an address with 0x anywhere in
    /// the function, of the build side names.
    pub function: Option<String>,
    /// old (default; new for view added): the build that function, from
    /// and to refer to.
    pub side: Option<String>,
    /// Keep rows whose name on either side contains this text, ignoring
    /// case.
    pub name_contains: Option<String>,
    /// Keep rows whose address on side is at or above this hexadecimal
    /// address (0x...).
    pub from: Option<String>,
    /// Keep rows whose address on side is below this hexadecimal address.
    pub to: Option<String>,
    /// Zero-based offset among rows (pseudocode hunk lines for pair). Use
    /// the previous next_offset.
    pub offset: Option<usize>,
    /// Rows per page, from 1 to 256. Defaults to 32 (64 hunk lines for
    /// pair).
    pub limit: Option<usize>,
    /// For view pair: diff the pseudocode line by line with each build's own
    /// variable names, labels and frame offsets, instead of comparing it
    /// under one mapping of them. Defaults to false.
    #[serde(default)]
    pub raw_lines: bool,
    /// Match without symbol and export names, as for stripped builds.
    /// Import thunks still match by import. Defaults to false.
    #[serde(default)]
    pub no_names: bool,
    /// Keep only rows whose function also differs in this other diff (its
    /// diff_id): changed, added, removed or unmatched there. The two diffs
    /// must share a build. With our rebuild of the old source against the
    /// new shipped build, also_changed_in the shipped old-to-new diff
    /// leaves out what the shipped update did not touch.
    pub also_changed_in: Option<String>,
    /// Leave out rows whose function differs in this other diff (its
    /// diff_id), such as a recorded residue (our source against the
    /// shipped build). The two diffs must share a build.
    pub except_changed_in: Option<String>,
    /// With except_changed_in: leave a row out only when its function
    /// changed the same way there, its counterparts in the two diffs'
    /// other builds having the same code: instructions, constants, and
    /// references to the same strings, imports (library and name), and
    /// callees and named data whose names are unique in each build (a
    /// callee with the same code of its own as well, one level deep: what
    /// the callee calls or reads in turn is not compared, and a change there
    /// shows on that callee's own row). A change not shown to be the same
    /// stays.
    #[serde(default)]
    pub except_same_change: bool,
    /// With except_same_change: leave out the changed pairs whose change that
    /// other diff's other build has already (in_third_build says
    /// already_there): the diff of that build and the new one, which must be
    /// in the store, proves that the function has the same code in both, with
    /// its parts and exception handlers. What is only partly there, new, not
    /// known or not proven stays. Defaults to
    /// false.
    #[serde(default)]
    pub except_already_there: bool,
    /// For view changed: only the pairs that use named data (a table, a list of
    /// fields) which holds something else in the new build's file. The rows
    /// name it in changed_data; view pair compares it row by row.
    /// filters.data_not_compared counts the pairs whose data was not compared,
    /// and says why. Defaults to false.
    #[serde(default)]
    pub changed_data: bool,
    /// Leave out changed pairs whose only kind of change is
    /// runtime_binding: the code and data are the same but for how names of
    /// the C++ runtime (operator delete, __cxa_guard_acquire, the classes
    /// of type information) are bound, which one build imports and the
    /// other links in, or which one binds by name and the other directly.
    /// Only ELF builds with symbols have such pairs: it takes proof that
    /// the definition is the runtime's, not one of the program's own. A
    /// pair of which anything else is not proven the same (the row's
    /// unproven says what) keeps the kinds it has, with
    /// runtime_binding_unproven beside them, and is listed. Names that are
    /// not proven to be the runtime's make the kind symbol_binding, which
    /// is always listed. Pairs of these kinds come last in view changed.
    /// The counts say how many of each there are.
    #[serde(default)]
    pub except_runtime_binding: bool,
    /// For view added and removed: list the functions of the C++ runtime
    /// and standard library and the import thunks too. Without it they are
    /// only counted (runtime_and_thunks), so that the program's own functions
    /// stand out. Defaults to false.
    #[serde(default)]
    pub show_runtime: bool,
    /// Leave out also the changed pairs of runtime_binding_unproven: the
    /// code is the same but for how names of the C++ runtime are bound, and
    /// something it refers to is not proven the same (the row's unproven
    /// says what).
    #[serde(default)]
    pub except_runtime_binding_unproven: bool,
    /// Leave out rows whose name on either side is one of these (names a
    /// reply with names true listed, recorded from an earlier diff). A name
    /// several functions of a build carry leaves none of them out; the
    /// reply's filters count them. An empty list leaves nothing out, and
    /// the reply's filters say so.
    #[serde(default)]
    pub except_names: Option<Vec<String>>,
    /// Add names: the names of every row of the view (all pages, both
    /// sides), to record and pass as except_names later; names several
    /// functions of their build carry are in shared_names instead.
    /// Defaults to false.
    #[serde(default)]
    pub names: bool,
    /// Give each function of a row its name demangled (demangled), beside
    /// its symbol name, where the name demangles. Defaults to false.
    #[serde(default)]
    pub demangle: bool,
    /// Reply shape: brief (default) or full. full adds function sizes and
    /// extents, both builds' function index and feature IDs and coverage,
    /// and the matcher's work.
    pub detail: Option<String>,
    /// Milliseconds this call may spend preparing (function indexes,
    /// features, matching) before it returns status preparing. Defaults to
    /// 2000. Maximum 600000.
    pub budget_ms: Option<u64>,
}

fn address(text: &Option<String>) -> Result<Option<u64>> {
    text.as_deref()
        .map(|text| match onecall::parse_subject(text)? {
            onecall::Subject::Address(address) => Ok(address),
            onecall::Subject::Name(_) => anyhow::bail!("from and to take 0x addresses"),
        })
        .transpose()
}

impl DiffRequest {
    /// The old and new binary, each an ID or a path.
    pub fn targets(&self) -> Result<(String, String)> {
        let pick = |id: &Option<String>, path: &Option<String>, label: &str| match (id, path) {
            (Some(id), None) => Ok(id.clone()),
            (None, Some(path)) => Ok(path.clone()),
            _ => anyhow::bail!("provide exactly one of {label}_binary_id or {label}_path"),
        };
        Ok((
            pick(&self.old_binary_id, &self.old_path, "old")?,
            pick(&self.new_binary_id, &self.new_path, "new")?,
        ))
    }

    pub fn request(&self) -> Result<bindiff::Request> {
        ensure!(
            self.budget_ms.is_none_or(|ms| ms <= onecall::MAX_BUDGET_MS),
            "budget_ms must be at most {}",
            onecall::MAX_BUDGET_MS
        );
        Ok(bindiff::Request {
            view: self.view.as_deref().unwrap_or("summary").parse()?,
            function: self
                .function
                .as_deref()
                .map(onecall::parse_subject)
                .transpose()?,
            side: self.side.as_deref().map(str::parse).transpose()?,
            name_contains: self.name_contains.clone(),
            from: address(&self.from)?,
            to: address(&self.to)?,
            offset: self.offset.unwrap_or(0),
            limit: self.limit,
            use_names: !self.no_names,
            raw_lines: self.raw_lines,
            detail: self.detail.as_deref().unwrap_or("brief").parse()?,
            also_changed_in: self.also_changed_in.clone(),
            except_changed_in: self.except_changed_in.clone(),
            except_same_change: self.except_same_change,
            except_already_there: self.except_already_there,
            changed_data: self.changed_data,
            except_runtime_binding: self.except_runtime_binding,
            show_runtime: self.show_runtime,
            except_runtime_binding_unproven: self.except_runtime_binding_unproven,
            except_names: self.except_names.clone(),
            except_names_notes: 0,
            names: self.names,
            demangle: self.demangle,
        })
    }

    /// The call to repeat, naming both builds by ID.
    pub fn retry(&self, old: &str, new: &str) -> Value {
        json!({
            "tool": "diff_binaries",
            "arguments": {
                "old_binary_id": old,
                "new_binary_id": new,
                "view": self.view,
                "function": self.function,
                "side": self.side,
                "name_contains": self.name_contains,
                "from": self.from,
                "to": self.to,
                "offset": self.offset,
                "limit": self.limit,
                "no_names": self.no_names,
                "also_changed_in": self.also_changed_in,
                "except_changed_in": self.except_changed_in,
                "except_same_change": self.except_same_change,
                "except_already_there": self.except_already_there,
                "changed_data": self.changed_data,
                "except_runtime_binding": self.except_runtime_binding,
                "show_runtime": self.show_runtime,
                "except_runtime_binding_unproven": self.except_runtime_binding_unproven,
                "except_names": self.except_names,
                "names": self.names,
                "demangle": self.demangle,
                "detail": self.detail,
                "budget_ms": self.budget_ms,
            },
        })
    }
}
