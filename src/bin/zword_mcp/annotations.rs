//! Requests of the saved-annotation tools (batch 10, track annot). The
//! logic is in `zword::annotations::tools`.

use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;
use serde_json::{Value, json};
use zword::annotations::{Source, carry, review, tools::Writer};

use super::BinaryRef;

#[derive(Deserialize, JsonSchema)]

pub(crate) struct AnnotateRequest {
    #[serde(flatten)]
    pub binary: BinaryRef,
    /// 1 to 4096 edits, applied together as one revision or not at all.
    /// Each edit is an object with `kind` and, by kind:
    /// function_name {address, value: name}; function_comment {address,
    /// value: text}; address_comment {address, value: text} (shown at the
    /// end of the pseudocode line of that instruction); global_name
    /// {address, value: name}; variable_name {address: the function,
    /// variable: the identifier the pseudocode prints such as v3 or
    /// stack_28, value: new name}; call_target {address: an indirect call
    /// instruction, value: the address of the function it calls} (shown as
    /// stated, beside the call the code makes); note {key, value: text}; tag {key}.
    /// Add `op: "remove"` (and no value) to delete an entry. Example:
    /// [{"kind":"function_name","address":"0x401000","value":"parse_header"},
    /// {"kind":"variable_name","address":"0x401000","variable":"v3","value":"length"}].
    pub edits: Vec<Value>,
    /// agent (default) or user: who states these annotations. A label the
    /// caller chooses; the server does not check it.
    pub by: Option<String>,
    /// Optional writer label (1 to 64 bytes).
    pub author: Option<String>,
    /// Apply only at this revision; otherwise status conflict.
    pub expected_revision: Option<u64>,
}

impl AnnotateRequest {
    pub fn writer(&self) -> anyhow::Result<Writer> {
        writer(self.by.as_deref(), &self.author, self.expected_revision)
    }
}

fn writer(
    by: Option<&str>,
    author: &Option<String>,
    expected: Option<u64>,
) -> anyhow::Result<Writer> {
    Ok(Writer {
        by: by.map(str::parse).transpose()?.unwrap_or(Source::Agent),
        author: author.clone(),
        expected_revision: expected,
    })
}

#[derive(Deserialize, JsonSchema)]

pub(crate) struct ListAnnotationsRequest {
    #[serde(flatten)]
    pub binary: BinaryRef,
    /// Only this kind.
    pub kind: Option<String>,
    /// Text in the key or value, any case.
    pub query: Option<String>,
    /// Only this address (hex), with its function's variables.
    pub address: Option<String>,
    /// Only this key.
    pub key: Option<String>,
    /// History of one entry (kind and address or key).
    #[serde(default)]
    pub history: bool,
    /// History: the previous next_before.
    pub before: Option<u64>,
    /// Zero-based offset among matching entries. Use the previous next_offset.
    pub offset: Option<usize>,
    /// Entries per page, from 1 to 256. Defaults to 64.
    pub limit: Option<usize>,
    /// brief (default) cuts values at 512 bytes; full does not.
    pub detail: Option<String>,
}

#[derive(Deserialize, JsonSchema)]

pub(crate) struct ExportAnnotationsRequest {
    #[serde(flatten)]
    pub binary: BinaryRef,
    /// The previous next_offset.
    pub offset: Option<usize>,
    /// When paging: the first page's revision.
    pub revision: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]

pub(crate) struct ImportAnnotationsRequest {
    #[serde(flatten)]
    pub binary: BinaryRef,
    /// A document returned by export_annotations.
    pub document: Value,
    /// merge (default) or replace.
    pub mode: Option<String>,
    /// Accept another binary's document; addresses are kept.
    #[serde(default)]
    pub allow_other_binary: bool,
    /// agent (default) or user, for entries without one.
    pub by: Option<String>,
    /// Optional writer label.
    pub author: Option<String>,
    /// Apply only at this revision.
    pub expected_revision: Option<u64>,
}

impl ImportAnnotationsRequest {
    pub fn writer(&self) -> anyhow::Result<Writer> {
        writer(self.by.as_deref(), &self.author, self.expected_revision)
    }

    pub fn replace(&self) -> anyhow::Result<bool> {
        match self.mode.as_deref() {
            None | Some("merge") => Ok(false),
            Some("replace") => Ok(true),
            Some(other) => anyhow::bail!("mode must be merge or replace, not {other}"),
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CarryAnnotationsRequest {
    /// 64-digit binary ID of the annotated old build. Provide old_binary_id
    /// or old_path, not both.
    pub old_binary_id: Option<String>,
    /// Local file of the old build under the server's import root.
    pub old_path: Option<String>,
    /// 64-digit binary ID of the new build. Provide new_binary_id or
    /// new_path, not both.
    pub new_binary_id: Option<String>,
    /// Local file of the new build under the server's import root.
    pub new_path: Option<String>,
    /// Say what would be carried and write nothing.
    #[serde(default)]
    pub dry_run: bool,
    /// Match without the names both builds observe.
    #[serde(default)]
    pub no_names: bool,
    /// The entries to list: carried, check, not_carried or already_there.
    /// By default check and not_carried.
    pub list: Option<String>,
    /// List only the entries with this reason.
    pub reason: Option<String>,
    /// List only the entries of this kind.
    pub kind: Option<String>,
    /// The previous next_offset.
    pub offset: Option<usize>,
    /// Entries per page, 1 to 256 (default 64).
    pub limit: Option<usize>,
    /// Milliseconds of preparation before status preparing (default 2000).
    pub budget_ms: Option<u64>,
}

impl CarryAnnotationsRequest {
    pub fn targets(&self) -> anyhow::Result<(String, String)> {
        let pick = |id: &Option<String>, path: &Option<String>, label: &str| match (id, path) {
            (Some(one), None) | (None, Some(one)) => Ok(one.clone()),
            _ => anyhow::bail!("provide exactly one of {label}_binary_id or {label}_path"),
        };
        Ok((
            pick(&self.old_binary_id, &self.old_path, "old")?,
            pick(&self.new_binary_id, &self.new_path, "new")?,
        ))
    }

    pub fn request(&self) -> anyhow::Result<carry::Request> {
        anyhow::ensure!(
            self.budget_ms
                .is_none_or(|ms| ms <= zword::onecall::MAX_BUDGET_MS),
            "budget_ms must be at most {}",
            zword::onecall::MAX_BUDGET_MS
        );
        Ok(carry::Request {
            dry_run: self.dry_run,
            use_names: !self.no_names,
            list: self.list.as_deref().map(str::parse).transpose()?,
            reason: self.reason.clone(),
            kind: self.kind.clone(),
            offset: self.offset.unwrap_or(0),
            limit: self.limit.unwrap_or(carry::DEFAULT_LIMIT),
        })
    }

    pub fn retry(&self, old: &str, new: &str) -> Value {
        json!({
            "tool": "carry_annotations",
            "arguments": {
                "old_binary_id": old, "new_binary_id": new,
                "dry_run": self.dry_run, "no_names": self.no_names,
                "list": self.list, "reason": self.reason, "kind": self.kind,
                "offset": self.offset, "limit": self.limit, "budget_ms": self.budget_ms,
            },
        })
    }
}

#[derive(Deserialize, JsonSchema)]
pub(crate) struct ReviewAnnotationsRequest {
    #[serde(flatten)]
    pub binary: BinaryRef,
    /// Only the entries of this level: likely or check.
    pub level: Option<String>,
    /// Only the entries with this reason.
    pub reason: Option<String>,
    /// Only those of annotations of this kind (function_name, ...).
    pub kind: Option<String>,
    /// Only those about this address (hex) of the old or the new build.
    pub address: Option<String>,
    /// open (default), closed or all.
    pub state: Option<String>,
    /// The previous next_offset.
    pub offset: Option<usize>,
    /// Entries per page, 1 to 256 (default 64).
    pub limit: Option<usize>,
    /// Close the entry with this key, instead of a list.
    pub close: Option<String>,
    /// Open the entry with this key again, instead of a list.
    pub reopen: Option<String>,
    /// Close, as one revision and without a look at each, all open entries of level likely carried from this old build (its binary ID or the first 16 digits). Only when the user accepts that a few of the names can be wrong.
    pub close_likely: Option<String>,
    /// Open the entries again that close_likely closed as this revision.
    pub reopen_likely: Option<u64>,
    /// agent (default) or user: who closes it.
    pub by: Option<String>,
    /// Optional writer label.
    pub author: Option<String>,
}

/// A change of the state of review entries.
pub(crate) enum ReviewChange {
    /// Of one entry, by its key.
    Close(String),
    Reopen(String),
    /// Of the likely ones carried from this build.
    CloseLikely(String),
    /// Of those closed as this revision.
    ReopenLikely(u64),
}

impl ReviewAnnotationsRequest {
    pub fn writer(&self) -> anyhow::Result<Writer> {
        writer(self.by.as_deref(), &self.author, None)
    }

    /// What to change instead of a list.
    pub fn change(&self) -> anyhow::Result<Option<ReviewChange>> {
        let mut changes = [
            self.close.clone().map(ReviewChange::Close),
            self.reopen.clone().map(ReviewChange::Reopen),
            self.close_likely.clone().map(ReviewChange::CloseLikely),
            self.reopen_likely.map(ReviewChange::ReopenLikely),
        ]
        .into_iter()
        .flatten();
        let change = changes.next();
        anyhow::ensure!(
            changes.next().is_none(),
            "give one of close, reopen, close_likely and reopen_likely"
        );
        let filtered = [&self.level, &self.reason, &self.kind, &self.address];
        anyhow::ensure!(
            !matches!(
                change,
                Some(ReviewChange::CloseLikely(_) | ReviewChange::ReopenLikely(_))
            ) || filtered.iter().all(|filter| filter.is_none()),
            "close_likely and reopen_likely take no filter"
        );
        Ok(change)
    }

    pub fn request(&self) -> review::Request {
        let default = review::Request::default();
        review::Request {
            level: self.level.clone(),
            reason: self.reason.clone(),
            kind: self.kind.clone(),
            address: self.address.clone(),
            state: self.state.clone().unwrap_or(default.state),
            offset: self.offset.unwrap_or(0),
            limit: self.limit.unwrap_or(default.limit),
        }
    }
}
