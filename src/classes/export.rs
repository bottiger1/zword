//! `zword vtables`: every vtable of the class model with all its slots, one
//! tab separated line per slot. The tables, slots and names are those
//! `zword class` shows ([`super::tools::read_class`]).

use std::{
    collections::{BTreeSet, HashMap},
    fs::OpenOptions,
    io::{self, BufWriter, Write},
    path::PathBuf,
};

use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};

use super::{ClassModel, Extent, SlotTarget, Source, itanium::pure_routine, tools};
use crate::{
    function_index::FunctionIndex,
    onecall::{Session, hex},
};

/// The first line.
pub const HEADER: &str = "class\ttable\tsubobject_offset\tslot\tslot_offset\tkind\tfunction\tname\t\
    name_source\tdefined_by\tsource\tentry\ttable_end";

#[derive(clap::Args, Debug, Clone)]
pub struct VtablesArgs {
    /// Only tables of classes whose name contains this text
    /// (case-insensitive).
    #[arg(long)]
    pub query: Option<String>,
    /// Write the lines to this new file instead of printing them. The reply
    /// then gives the counts.
    #[arg(long)]
    pub out: Option<PathBuf>,
}

impl VtablesArgs {
    /// What can be refused before any work.
    pub fn check(&self) -> Result<()> {
        if let Some(query) = &self.query {
            ensure!(query.len() <= 1024, "query must be at most 1024 bytes");
        }
        if let Some(path) = &self.out {
            ensure!(
                path.symlink_metadata().is_err(),
                "--out writes a new file; {} exists",
                path.display()
            );
        }
        Ok(())
    }
}

/// Lines written.
#[derive(Default)]
struct Counts {
    tables: usize,
    slots: usize,
    /// Tables the model has without one slot: they have no line.
    without_slots: usize,
    /// Tables whose slots were read up to [`super::MAX_SLOTS`].
    cut: usize,
}

/// A text as one field: no tab, line end or other control character, and
/// not the `#` of a comment line first.
fn field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        match c {
            '\\' => out.push_str("\\\\"),
            '#' if at == 0 => out.push_str("\\#"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                out.extend(c.escape_default());
            }
            c => out.push(c),
        }
    }
    out
}

/// The class whose member each function is, by the function's symbol: only
/// where all its symbols name one class.
fn members(model: &ClassModel) -> HashMap<u64, Option<usize>> {
    let mut found: HashMap<u64, Option<usize>> = HashMap::new();
    for (class, entry) in model.classes.iter().enumerate() {
        let symbols = entry
            .constructors
            .iter()
            .chain(&entry.destructors)
            .filter(|(_, source)| *source == Source::Symbol)
            .map(|(address, _)| *address)
            .chain(entry.methods.iter().map(|(address, _)| *address));
        for address in symbols {
            found
                .entry(address)
                .and_modify(|known| {
                    if *known != Some(class) {
                        *known = None;
                    }
                })
                .or_insert(Some(class));
        }
    }
    found
}

/// `class` and its bases, directly or not.
fn with_bases(model: &ClassModel, class: usize) -> BTreeSet<usize> {
    let mut seen = BTreeSet::from([class]);
    let mut work = vec![class];
    while let Some(next) = work.pop() {
        for base in &model.classes[next].bases {
            if let Some(base) = base.class
                && seen.insert(base)
            {
                work.push(base);
            }
        }
    }
    seen
}

fn write_tables(
    out: &mut dyn Write,
    index: &FunctionIndex,
    model: &ClassModel,
    extents: &[Extent],
    query: Option<&str>,
) -> io::Result<Counts> {
    let macho = model.format == "macho";
    let needle = query.map(str::to_lowercase);
    let members = members(model);
    let mut counts = Counts::default();
    writeln!(out, "{HEADER}")?;
    for (position, table) in model.vtables.iter().enumerate() {
        let class_name = table.class_name(model);
        if let Some(needle) = &needle {
            let raw = table
                .class
                .and_then(|class| model.classes[class].raw_name.as_deref());
            if !class_name.to_lowercase().contains(needle)
                && !raw.is_some_and(|raw| raw.to_lowercase().contains(needle))
            {
                continue;
            }
        }
        if table.slots.is_empty() {
            counts.without_slots += 1;
            continue;
        }
        counts.tables += 1;
        let class_text = field(&class_name);
        let address = hex(table.address);
        let bases = table.class.map(|class| with_bases(model, class));
        let extent = extents.get(position).copied().unwrap_or(Extent {
            known: 0,
            group_end: None,
        });
        // The symbol of the group states the end when the slots reach it,
        // or when the next table's header inside the group ends them.
        let after = table.address.saturating_add(8 * table.slots.len() as u64);
        let end = if table.end == "slot_bound" {
            counts.cut += 1;
            "cut"
        } else if extent
            .group_end
            .is_some_and(|end| after == end || after < end && table.end == "next_table")
        {
            "observed"
        } else {
            "inferred"
        };
        for (slot, target) in table.slots.iter().enumerate() {
            let mut function = "-".to_owned();
            let mut defined_by = "-".to_owned();
            let (kind, name, name_source) = match target {
                SlotTarget::Code(address) => {
                    function = hex(*address);
                    if let Some(&Some(class)) = members.get(address)
                        && bases.as_ref().is_some_and(|bases| bases.contains(&class))
                    {
                        defined_by = field(&model.classes[class].name);
                    }
                    match tools::function_label(index, *address, macho) {
                        Some(name) => (routine(&name).unwrap_or("code"), field(&name), "symbol"),
                        None => ("code", field(&model.slot_name(position, slot)), "inferred"),
                    }
                }
                SlotTarget::Import(name) => {
                    (routine(name).unwrap_or("import"), field(name), "import")
                }
                SlotTarget::Null => ("null", "-".to_owned(), "-"),
            };
            writeln!(
                out,
                "{class_text}\t{address}\t{}\t{slot}\t{}\t{kind}\t{function}\t{name}\t{name_source}\t\
                 {defined_by}\t{}\t{}\t{end}",
                table.offset,
                hex(8 * slot as u64),
                tools::source_name(table.source),
                if slot < extent.known {
                    "observed"
                } else {
                    "inferred"
                },
            )?;
            counts.slots += 1;
        }
    }
    Ok(counts)
}

/// The kind of a slot that holds the run-time routine of a pure or deleted
/// virtual function.
fn routine(name: &str) -> Option<&'static str> {
    pure_routine(name).then(|| {
        if name.contains("deleted") {
            "deleted"
        } else {
            "pure"
        }
    })
}

/// `zword vtables`: the lines on standard output, or in `args.out` with a
/// reply that counts them. What a bound left out is said in `# partial:`
/// lines at the end, and on standard error.
pub fn vtables(session: &Session<'_>, args: &VtablesArgs) -> Result<Value> {
    let unfinished = |answer: Value| {
        anyhow!(
            "no vtables were written: {} ({})",
            answer["message"].as_str().unwrap_or("not finished"),
            answer["status"].as_str().unwrap_or("unknown")
        )
    };
    let (index, model) = match tools::prepared(session, true)? {
        Ok(prepared) => prepared,
        Err(response) => return Err(unfinished(response)),
    };
    ensure!(
        model.unsupported.is_none(),
        "no vtables were written: {}",
        model.unsupported.as_deref().unwrap_or_default()
    );
    let mut reasons = model.partial_reasons.clone();
    match session.references(&index, 1, 2, &|_| Value::Null)? {
        Ok(refs) => {
            let coverage = &refs.header.coverage;
            if coverage.row_limit_reached
                || coverage.decode_limit_reached
                || coverage.unreadable_functions > 0
            {
                reasons.push(
                    "not all code was read for the addresses it stores: tables without RTTI may \
                     be missing"
                        .into(),
                );
            }
        }
        Err(response) => return Err(unfinished(response)),
    }
    let extents = match session.image()? {
        Ok((_, image)) => super::extents(image, &model),
        Err(message) => return Err(anyhow!("no vtables were written: {message}")),
    };
    let mut write = |out: &mut dyn Write| -> io::Result<Counts> {
        let mut out = BufWriter::new(out);
        let counts = write_tables(&mut out, &index, &model, &extents, args.query.as_deref())?;
        if counts.cut > 0 {
            reasons.push(format!(
                "{} tables have more than the {} slots read",
                counts.cut,
                super::MAX_SLOTS
            ));
        }
        for reason in &reasons {
            writeln!(out, "# partial: {}", field(reason))?;
        }
        out.flush()?;
        Ok(counts)
    };
    let counts = match &args.out {
        Some(path) => {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .with_context(|| format!("creating {}", path.display()))?;
            write(&mut file)
                .with_context(|| format!("writing {} (the file is not complete)", path.display()))?
        }
        None => match write(&mut io::stdout().lock()) {
            // The reader has what it wanted (`| head`).
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(json!({})),
            written => written.context("writing the vtables")?,
        },
    };
    for reason in &reasons {
        eprintln!("zword vtables: partial: {reason}");
    }
    let mut reply = json!({
        "status": if reasons.is_empty() { "complete" } else { "partial" },
        "binary_id": session.binary_id,
        "abi": model.abi,
        "path": args.out,
        "tables": counts.tables,
        "slots": counts.slots,
        "tables_without_slots": counts.without_slots,
    });
    if !reasons.is_empty() {
        reply["partial_reasons"] = json!(reasons);
    }
    let note = if model.classes.is_empty() && model.vtables.is_empty() {
        Some(tools::NO_RTTI.to_owned())
    } else if counts.tables + counts.without_slots == 0 && args.query.is_some() {
        Some("No table is of a class whose name contains the query.".to_owned())
    } else {
        None
    };
    if let Some(note) = note {
        eprintln!("zword vtables: {note}");
        reply["note"] = json!(note);
    }
    if args.out.is_none() && counts.without_slots > 0 {
        eprintln!(
            "zword vtables: {} tables have no slot and no line",
            counts.without_slots
        );
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::field;

    #[test]
    fn a_name_is_one_field_whatever_it_holds() {
        assert_eq!(field("ns::Box<int, 2>"), "ns::Box<int, 2>");
        assert_eq!(field("a\tb\nc\r"), "a\\tb\\nc\\r");
        assert_eq!(field("#x\\y#"), "\\#x\\\\y#");
        assert_eq!(field("\u{1}"), "\\u{1}");
    }
}
