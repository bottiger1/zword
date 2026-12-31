//! The read-time layers of `zword decompile` applied to the rows of a
//! sweep export ([`super::ExportText::Read`]): saved annotations and the
//! names of applied library signatures, saved types, and the class layer
//! (resolved virtual calls, `Class::slot_N` names, declarations typed from
//! the function's own symbol). Each row's stored lines go through the same
//! code as a decompile answer of the whole function, so a row shows what a
//! read shows. Stored text, tokens and artifact IDs are not changed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::decomp_store::SavedDecompilation;
use crate::decompile::SourceLine;
use crate::decompile::guesses::Guesses;
use crate::lookup::{self, OpenedImage};
use crate::onecall::{self, IndexCache, ReturnedLines, Session, Tool, hex};

/// Which read-time layers the rows of an export show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadLayers {
    /// Saved annotations and the names of applied library signatures.
    pub annotations: bool,
    /// Saved types, when annotations are shown.
    pub types: bool,
    /// Resolved virtual calls, slot names and class-typed declarations.
    pub classes: bool,
    /// With `annotations`: variable names inferred from evidence.
    pub names: bool,
    /// With `classes`: write the whole structure of every class to
    /// `<output>.classes.h` beside the rows.
    pub class_header: bool,
    /// The `--readable` view (`crate::decompile::guesses`), applied to
    /// each row last.
    pub readable: bool,
    /// Threads that apply the layers, each with its own opened image.
    pub workers: usize,
}

impl ReadLayers {
    /// Whether any layer is shown.
    pub fn any(self) -> bool {
        self.annotations || self.classes
    }
}

/// The image opener of a presenter's session.
pub(super) fn opener<'a>(
    root: &'a Path,
    binary_id: &'a str,
) -> impl Fn() -> anyhow::Result<(PathBuf, OpenedImage)> + 'a {
    move || {
        let snapshot = crate::store::open_snapshot(root, binary_id)?;
        let image = lookup::open_image(&snapshot, |path| {
            crate::native_view::ImageSource::resolve_in_store(root, path)
        })?;
        Ok((snapshot, image))
    }
}

/// One thread's session for applying the layers.
pub(super) struct Presenter<'a> {
    pub(super) session: Session<'a>,
    index: Option<Arc<crate::function_index::FunctionIndex>>,
    layers: ReadLayers,
}

impl<'a> Presenter<'a> {
    pub(super) fn new(
        root: &'a Path,
        binary_id: &'a str,
        open: &'a dyn Fn() -> anyhow::Result<(PathBuf, OpenedImage)>,
        cache: &'a IndexCache,
        layers: ReadLayers,
    ) -> Self {
        let mut session = Session::new(root, binary_id, open);
        session.cache = Some(cache);
        // Every row shows the class layer or none does.
        session.budget = crate::onecall::Budget::unbounded();
        // What the rows and the class header beside them rest on: an
        // annotation counts only where the export shows annotations.
        session.annotations_shown.set(layers.annotations);
        session.types_shown.set(layers.annotations && layers.types);
        session.readable_shown.set(layers.readable);
        // The function index names each row's function; without it (a
        // store that cannot hold one) the class layer is left out rather
        // than trying to build the index again for every row.
        let index = match session.functions(0, 1) {
            Ok(Ok(index)) => Some(index),
            _ => None,
        };
        // The class layer names unnamed slot functions from a model this
        // process built; building it first makes every row see the same
        // model whatever order the rows are shown in.
        let classes = layers.classes
            && index.is_some()
            && matches!(crate::classes::tools::prepared(&session, false), Ok(Ok(_)));
        Self {
            session,
            index,
            layers: ReadLayers { classes, ..layers },
        }
    }

    /// Whether rows show the `--readable` view.
    pub(super) fn readable(&self) -> bool {
        self.layers.readable
    }

    /// The name an annotation gives the function at `address`, as texts print
    /// it, where the rows show annotations.
    pub(super) fn annotated_name(&self, address: u64) -> Option<String> {
        if !self.layers.annotations {
            return None;
        }
        let set = crate::annotations::load(self.session.root, self.session.binary_id).ok()?;
        crate::annotations::present::function_shown(&set, address)
    }

    /// The text of each stored line of a whole decompilation as `zword
    /// decompile` shows it, one per line, and the lines the class layer
    /// prints before the function (the definition of the structure of the
    /// class of `this`). No texts when no layer changed a line or the
    /// layers' text does not line up with the stored lines.
    /// Also the guesses the layers made for the `--readable` view, and why
    /// the text is partial where the stored one is not.
    pub(super) fn shown(&self, saved: &SavedDecompilation, lines: Arc<ReturnedLines>) -> Shown {
        if lines.lines.is_empty() {
            return Shown::default();
        }
        let entry = saved.address;
        let function = self
            .index
            .as_ref()
            .and_then(|index| {
                let function = index.at_entry(entry)?;
                Some(onecall::function_json(index, &function))
            })
            .unwrap_or(Value::Null);
        let mut pseudocode = String::new();
        for line in &lines.lines {
            pseudocode.push_str(&line.text);
            pseudocode.push('\n');
        }
        let answer = json!({
            "status": saved.status,
            "binary_id": self.session.binary_id,
            "address": hex(entry),
            "function": function,
            "decompilation": {
                "artifact_id": saved.artifact_id,
                "graph_artifact_id": saved.graph_artifact_id,
                "status": saved.status,
                "coverage": saved.coverage,
                "line_count": lines.lines.len(),
                "unknown_count": saved.unknown_count,
                "library_types": saved.library_types,
                "return_type": saved.return_type,
            },
            "graph": {"artifact_id": saved.graph_artifact_id},
            "offset": 0,
            "lines_returned": lines.lines.len(),
            "next_offset": Value::Null,
            "complete_text": true,
            "pseudocode": pseudocode,
        });
        self.session.keep_returned(lines.clone());
        let session = &self.session;
        let classes = self.layers.classes;
        let view = crate::annotations::present::View {
            annotations: self.layers.annotations,
            types: self.layers.types,
            quiet: false,
            names: self.layers.names,
            // Applied to the row, after its quiet view.
            readable: false,
            rows: true,
            readable_rows: self.layers.readable,
            // `row_lines` prints it.
            partial_line: false,
        };
        let shown = crate::annotations::present::finish_view(session, answer, view, |answer| {
            crate::classes::present::finish(
                session,
                Tool::Decompile,
                classes,
                self.layers.readable,
                answer,
                |answer| answer,
            )
        });
        let partial = crate::annotations::present::partial_under_types(saved.status, &shown)
            .map(str::to_owned);
        let settled = crate::annotations::present::complete_under_types(saved.status, &shown);
        let stale = Some(&shown["annotations"]["stale_variables"])
            .filter(|stale| !stale.is_null())
            .cloned();
        let Some(text) = shown["pseudocode"].as_str() else {
            return Shown {
                partial,
                settled,
                stale,
                ..Shown::default()
            };
        };
        let texts = (text != pseudocode)
            .then(|| {
                text.split_terminator('\n')
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .filter(|texts| texts.len() == lines.lines.len());
        let given = session.given_way.borrow().clone();
        Shown {
            variables: shown["types"]["frame_variables"]
                .as_object()
                .filter(|_| texts.is_some())
                .cloned()
                .unwrap_or_default(),
            texts,
            stored: given.map(|given| {
                Arc::new(ReturnedLines {
                    lines: lines.lines.iter().map(|line| given.line(line)).collect(),
                    artifact_id: lines.artifact_id.clone(),
                    ..*lines
                })
            }),
            definition: crate::classes::present::lines_before(&shown["classes"])
                .into_iter()
                .map(str::to_owned)
                .collect(),
            guesses: Guesses::from_json(&shown["classes"]["readable"])
                .with_references(&shown["types"]),
            partial,
            settled,
            stale,
        }
    }
}

/// What the layers show of a whole decompilation ([`Presenter::shown`]).
#[derive(Default)]
pub(super) struct Shown {
    /// The text of each stored line, where a layer changed one.
    pub(super) texts: Option<Vec<String>>,
    /// The stored lines with the names `texts` has for the values whose own
    /// the program uses (`annotations::value_names`), where it has others.
    pub(super) stored: Option<Arc<ReturnedLines>>,
    /// The lines before the function.
    pub(super) definition: Vec<String>,
    pub(super) guesses: Guesses,
    /// The frame slots the types name in it, with their declarations.
    pub(super) variables: serde_json::Map<String, Value>,
    /// Why the shown text is partial where the stored text is complete.
    pub(super) partial: Option<String>,
    /// The types settle all the stored text is partial for.
    pub(super) settled: bool,
    /// The names and types of variables that are not applied.
    pub(super) stale: Option<Value>,
}

/// The lines of a row: each stored line through the layers' text `shown`,
/// then the quiet view when `quiet`, after the `// partial:` line (every
/// view of a partial decompilation starts with it) and the class layer's
/// `definition` lines. Lines the class layer left out are dropped.
pub(super) fn row_lines<'l>(
    lines: &'l [SourceLine],
    shown: Option<&'l [String]>,
    partial: Option<&'l str>,
    definition: &'l [String],
    quiet: bool,
) -> impl Iterator<Item = std::borrow::Cow<'l, str>> + 'l {
    use std::borrow::Cow;
    partial
        .map(Cow::Borrowed)
        .into_iter()
        .chain(definition.iter().map(|line| Cow::Borrowed(line.as_str())))
        .chain(
            lines
                .iter()
                .enumerate()
                .filter_map(move |(position, line)| row_line(line, shown, position, quiet)),
        )
}

/// What a row shows of the stored line at `position` ([`row_lines`]).
fn row_line<'l>(
    line: &'l SourceLine,
    shown: Option<&'l [String]>,
    position: usize,
    quiet: bool,
) -> Option<std::borrow::Cow<'l, str>> {
    use std::borrow::Cow;
    let text = shown.map_or(line.text.as_str(), |shown| shown[position].as_str());
    if text == crate::classes::fields::HIDDEN_LINE {
        return None;
    }
    if !quiet {
        Some(Cow::Borrowed(text))
    } else if shown.is_none() {
        crate::decompile::quiet::stored(line)
    } else {
        crate::decompile::quiet::project(line, text).map(Cow::Owned)
    }
}

/// The quiet lines of a row of the `--readable` view, before its guesses:
/// [`row_lines`] without the private stores
/// (`crate::decompile::private_stores`), and the slots of those; before
/// them the place in `lines` of the stored line each of these shows.
pub(super) fn readable_lines(
    session: &Session<'_>,
    lines: &[SourceLine],
    shown: Option<&[String]>,
    partial: Option<&str>,
    definition: &[String],
) -> crate::decompile::private_stores::Shown {
    let projected = lines
        .iter()
        .enumerate()
        .map(|(position, line)| {
            row_line(line, shown, position, true).map(std::borrow::Cow::into_owned)
        })
        .collect();
    let mut body = crate::decompile::private_stores::leave_out(
        lines,
        projected,
        &|store, register, offset| session.saves_register(store, register, offset),
    );
    let head = partial.map(str::to_owned).into_iter();
    let texts = head
        .chain(definition.iter().cloned())
        .chain(std::mem::take(&mut body.lines))
        .collect();
    let places = std::iter::repeat_n(None, usize::from(partial.is_some()) + definition.len())
        .chain(std::mem::take(&mut body.places))
        .collect();
    crate::decompile::private_stores::Shown {
        lines: texts,
        places,
        ..body
    }
}
