//! One line in the place of a part's text (`--readable`).
//!
//! A part of another function (a later row of a PE x64 function's unwind
//! chain, an x86-64 ELF cold part) has a text of its own, and its owner's
//! text mostly shows the same code again. The readable view prints only
//! `// part of f (0x...), printed there` for a part where the owner's
//! readable text is shown to hold it: every instruction of the part's unwind
//! row that the part's text cites is cited by a line of the owner's whose
//! content the text as printed still has. `decompile::line_trace` follows the
//! lines through the passes that rewrite them, and a store in the frame that
//! the view leaves out counts by the record of the rule that does so
//! (`decompile::private_stores`). Where that is not shown, for whatever
//! reason, the part keeps its text, as it does when code outside its owner
//! enters it, or when its text is complete and the owner's is partial. Such a
//! text names the bytes of the owner's frame as the owner's text does, where
//! that declares the frame as a structure (`decompile::owner_frame`). The
//! store holds both texts whole.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};

use serde_json::{Value, json};

use super::export::{RowSource, read_row_text};
use super::view::{Presenter, ReadLayers};
use crate::decompile::line_trace::Fate;
use crate::decompile::owner_frame::OwnerFrame;
use crate::decompile::owner_slots::{self, OwnerSlots};
use crate::decompile::private_stores::FrameStore;
use crate::decompile::return_uses::CallerIndex;
use crate::decompile::stack_floor::StackFacts;
use crate::decompile::{DecompilationStatus, SourceLine};
use crate::image::Image;
use crate::onecall::Session;

/// What a readable text shows of its function's instructions.
#[derive(Debug, Default)]
pub(super) struct ShownCode {
    pub(super) status: Option<DecompilationStatus>,
    /// The instructions of a line whose content the text as printed has, and
    /// of the stores in the frame it leaves out by the rule for those
    /// (`decompile::private_stores`).
    printed: BTreeSet<u64>,
    /// Those of a line whose content it may have.
    cited: BTreeSet<u64>,
    /// Every instruction the stored text was made of.
    made_of: Vec<u64>,
    /// A line whose instructions are not all known: an origin cut to its
    /// size bound, or a call that names none.
    unknown: bool,
    /// The stack of the function, and the frame structure its text has.
    pub(super) stack: Option<StackFacts>,
    pub(super) frame: Option<OwnerFrame>,
    /// The variables its text has in the frame and above the return address.
    pub(super) slots: Option<OwnerSlots>,
    /// The lines that may be saves of registers, and the instruction of each
    /// that stores the register there; none where that is another one, or
    /// where more such lines read the same.
    saves: HashMap<String, Option<u64>>,
}

impl ShownCode {
    /// What `lines` cite, where `texts` are the lines of the view before its
    /// guesses, `fates` what became of each, `places` which of `lines` each
    /// shows, and `left_out` which of `lines` are stores the view leaves out.
    pub(super) fn of(
        row: &RowSource<'_>,
        lines: &[SourceLine],
        texts: &[String],
        fates: &[Fate],
        places: &[Option<usize>],
        left_out: &[usize],
    ) -> Option<Self> {
        const MAX_BYTES: u64 = 64 << 20;
        if texts.len() != places.len() || texts.len() != fates.len() {
            return None;
        }
        let provenance = crate::decomp_store::read_provenance_for_evidence(
            row.root,
            row.binary_id,
            row.address,
            row.pin,
            MAX_BYTES,
        )
        .ok()??;
        let cut: BTreeSet<u32> = provenance.truncated_origins.iter().copied().collect();
        let made_of = provenance.instructions.iter().map(|&(address, ..)| address);
        let mut code = Self {
            made_of: made_of.collect(),
            ..Self::default()
        };
        for ((text, place), &fate) in texts.iter().zip(places).zip(fates) {
            let Some(line) = place.and_then(|at| lines.get(at)) else {
                continue;
            };
            if fate == Fate::Unread {
                continue;
            }
            let text = text.trim();
            // A type may leave the value of a `return` out, whose
            // instructions the stored line still cites.
            let printed = fate == Fate::Shown && (text != "return;" || line.text.trim() == text);
            let mut any = false;
            for token in &line.tokens {
                code.unknown |= token.origin_truncated || cut.contains(&token.origin);
                for &at in provenance.members(token.origin) {
                    let Some(&(address, ..)) = provenance.instructions.get(at as usize) else {
                        code.unknown = true;
                        continue;
                    };
                    any = true;
                    code.cited.insert(address);
                    if printed {
                        code.printed.insert(address);
                    }
                }
            }
            if let Some((register, slot)) = owner_slots::register_store(text) {
                let store = (line.source.as_ref())
                    .filter(|source| owner_slots::stores(&source.bytes, register, slot.start))
                    .map(|source| source.address);
                (code.saves.entry(text.to_owned()))
                    .and_modify(|known| *known = None)
                    .or_insert(store);
            }
            code.unknown |= !any
                && !text.starts_with("//")
                && !text.starts_with("extern ")
                && text.ends_with(';')
                && text.contains('(');
        }
        // The one store of such a line, not what made its value: the one the
        // rule names, or the only instruction the line cites.
        for line in left_out.iter().filter_map(|&at| lines.get(at)) {
            let store = match &line.frame_store {
                Some(FrameStore::SavedRegister { store, .. }) => Some(*store),
                _ => {
                    let cited: BTreeSet<u64> = (line.tokens.iter())
                        .flat_map(|token| provenance.members(token.origin))
                        .filter_map(|&at| Some(provenance.instructions.get(at as usize)?.0))
                        .collect();
                    (cited.len() == 1)
                        .then(|| cited.into_iter().next())
                        .flatten()
                }
            };
            code.printed.extend(store);
        }
        Some(code)
    }

    /// Whether this text of an owner holds the code of the part `row` whose
    /// own text is `part`.
    pub(super) fn holds(&self, part: &Self, row: (u64, u64)) -> bool {
        let mut own = part.cited.range(row.0..row.1).peekable();
        // The text of a row that only saves registers shows what follows it.
        let shown = match own.peek() {
            Some(_) => own.all(|address| self.printed.contains(address)),
            None => !part.cited.is_empty() && part.cited.is_subset(&self.printed),
        };
        !part.unknown
            && shown
            // A complete text does not give way to a partial one.
            && (part.status != Some(DecompilationStatus::Complete)
                || self.status == Some(DecompilationStatus::Complete))
    }
}

/// The parts of an image and their owners, with what each owner's text shows
/// once it was read.
#[derive(Default)]
pub(super) struct Parts {
    owners: BTreeMap<u64, u64>,
    shown: HashMap<u64, OnceLock<Option<Arc<ShownCode>>>>,
}

impl Parts {
    pub(super) fn of(image: &Image) -> Self {
        Self::from(image.parts_of_functions())
    }

    fn from(owners: BTreeMap<u64, u64>) -> Self {
        let shown = owners
            .values()
            .map(|&owner| (owner, OnceLock::new()))
            .collect();
        Self { owners, shown }
    }

    pub(super) fn is_part(&self, address: u64) -> bool {
        self.owners.contains_key(&address)
    }

    /// Whether what the text of the function at `address` shows is asked for:
    /// an owner's, or that of a part which may give way to its owner's.
    pub(super) fn concerns(
        &self,
        image: &Image,
        address: u64,
        callers: impl Fn() -> Option<Arc<CallerIndex>> + Clone,
    ) -> bool {
        self.shown.contains_key(&address) || self.frame_row(image, address, callers).is_some()
    }

    /// The unwind row of the part at `address` with its owner, where no call
    /// or jump from outside the owner enters it: it runs in the owner's frame
    /// then, as the row says.
    fn frame_row(
        &self,
        image: &Image,
        address: u64,
        callers: impl Fn() -> Option<Arc<CallerIndex>> + Clone,
    ) -> Option<(u64, (u64, u64))> {
        let owner = *self.owners.get(&address)?;
        let row = (image.unwind_row_range(address)).filter(|row| row.0 == address)?;
        (callers()?.entered_only_by(owner, row)).then_some((owner, row))
    }

    /// The unwind row of the part at `address` with its owner, where nothing
    /// else goes there or may: others need the part's own text.
    fn own_row(
        &self,
        image: &Image,
        address: u64,
        callers: impl Fn() -> Option<Arc<CallerIndex>> + Clone,
    ) -> Option<(u64, (u64, u64))> {
        self.frame_row(image, address, callers.clone())
            .filter(|&(owner, row)| {
                callers().is_some_and(|callers| callers.only_its_own(owner, row))
            })
    }

    /// Note what the text of `owner` shows; nothing for another function.
    pub(super) fn note(&self, owner: u64, code: &Arc<ShownCode>) {
        if let Some(slot) = self.shown.get(&owner) {
            slot.get_or_init(|| Some(code.clone()));
        }
    }

    /// The owner whose text holds the part at `address`, whose own text shows
    /// `code`, with the status of the owner's text. `read` reads an owner's
    /// text where none was noted, and `callers` gives the image's calls and
    /// jumps: a part that code outside its owner goes to, or whose address
    /// something takes, is no one line.
    pub(super) fn printed_in(
        &self,
        image: &Image,
        address: u64,
        code: &ShownCode,
        read: impl FnOnce(u64) -> Option<Arc<ShownCode>>,
        callers: impl Fn() -> Option<Arc<CallerIndex>> + Clone,
    ) -> Option<Place> {
        let (owner, row) = self.own_row(image, address, callers)?;
        let shown = self
            .shown
            .get(&owner)?
            .get_or_init(|| read(owner))
            .as_ref()?;
        shown.holds(code, row).then(|| Place {
            owner,
            status: shown.status.unwrap_or(DecompilationStatus::Partial),
        })
    }

    /// Whether each of `instructions` has an unwind row of `owner`. The text
    /// of a part that ends in a jump to another function may go on with that
    /// function's code, where the bytes are its own frame's.
    fn all_in(&self, image: &Image, owner: u64, instructions: &[u64]) -> bool {
        let mut row = None;
        instructions.iter().all(|at| {
            if !row.is_some_and(|(start, end)| (start..end).contains(at)) {
                row = image.unwind_row_range(*at);
            }
            row.is_some_and(|(start, end)| {
                (start..end).contains(at)
                    && (start == owner || self.owners.get(&start) == Some(&owner))
            })
        })
    }

    /// Names the bytes of its owner's frame in the text `lines` of the part at
    /// `address`, whose own text shows `code`, as the owner's text does
    /// (`decompile::owner_frame`, `decompile::owner_slots`), and leaves out
    /// the saves of registers the part's unwind rows tell of, for a part that
    /// keeps its text. `read` and `callers` as for [`Self::printed_in`].
    /// Whether the text changed.
    pub(super) fn name_frame(
        &self,
        image: &Image,
        address: u64,
        code: &ShownCode,
        lines: &mut Vec<String>,
        read: impl FnOnce(u64) -> Option<Arc<ShownCode>>,
        callers: impl Fn() -> Option<Arc<CallerIndex>> + Clone,
    ) -> bool {
        let Some((owner, _)) = self.frame_row(image, address, callers) else {
            return false;
        };
        let Some(depth) = image.part_depth(address) else {
            return false;
        };
        let saved = |line: &str, register: &str, offset: i64| {
            let store = code.saves.get(line).copied().flatten();
            store.is_some_and(|store| image.saves_at(store, register, offset - depth))
        };
        let mut changed = owner_slots::leave_out_saves(lines, &saved);
        let shown =
            (self.shown.get(&owner)).and_then(|slot| slot.get_or_init(|| read(owner)).clone());
        if let (Some(shown), Some(stack)) = (shown, code.stack.as_ref()) {
            let name = owner_name(lines).unwrap_or_else(|| format!("sub_{owner:x}"));
            // The variables of the owner are none of another function's.
            let own = self.all_in(image, owner, &code.made_of);
            if let Some(frame) = shown.frame.as_ref().filter(|_| own) {
                changed |= frame.name_in(lines, depth, stack, &name).is_some();
            }
            if let Some(slots) = &shown.slots {
                let bare;
                let slots = match own {
                    true => slots,
                    false => {
                        bare = slots.without_variables();
                        &bare
                    }
                };
                changed |= slots.name_in(lines, depth, stack, &name);
            }
        }
        changed
    }
}

/// The name of its owner in the text of a part.
fn owner_name(texts: &[String]) -> Option<String> {
    texts.iter().find_map(|line| {
        let (name, _) = line.strip_prefix("// part of ")?.split_once(": ")?;
        Some(name.to_owned())
    })
}

/// Where the code of a part is printed.
pub(super) struct Place {
    pub(super) owner: u64,
    pub(super) status: DecompilationStatus,
}

impl Place {
    /// The line that stands for the part's text; `texts` are the lines of that
    /// text, which name the owner as the store does. The `// partial:` line of
    /// a partial text stays above it.
    pub(super) fn line(&self, texts: &[String], presenter: &Presenter<'_>) -> String {
        let name = (presenter.annotated_name(self.owner))
            .or_else(|| owner_name(texts))
            .unwrap_or_else(|| format!("sub_{:x}", self.owner));
        let partial = if self.status == DecompilationStatus::Complete {
            ""
        } else {
            " (partial)"
        };
        let head = texts.first().filter(|line| line.starts_with("// partial:"));
        let head = head.map(|line| format!("{line}\n")).unwrap_or_default();
        format!(
            "{head}// part of {name} ({:#x}), printed there{partial}",
            self.owner
        )
    }

    pub(super) fn json(&self) -> Value {
        json!({"address": format!("{:#x}", self.owner), "status": self.status})
    }
}

/// Put one line in the place of the text of an answer of `decompile
/// --readable` for a part of another function, where that function's text,
/// in the view `layers` give, prints the part's code: what the row of an
/// export has. A second line says how to get the part's own text. `false`
/// where the answer keeps its text. For an answer `finish_view` made that is
/// not cut to its page yet. A part that keeps its text names the bytes of its
/// owner's frame as the owner's text does ([`Parts::name_frame`]).
pub fn stand_in(session: &Session<'_>, layers: ReadLayers, answer: &mut Value) -> bool {
    match found_in(session, layers, answer) {
        Some(Instead::Line(place, line)) => {
            answer["pseudocode"] = json!(format!("{line}\n{OWN_TEXT}\n"));
            answer["status"] = json!("part");
            answer["part_of"] = place.json();
            session.asked_page.replace(None);
            session.shown_lines.replace(None);
            true
        }
        Some(Instead::Text(lines)) => {
            if let Some(shown) = session.shown_lines.borrow_mut().as_mut() {
                let before = answer["pseudocode"].as_str().unwrap_or_default();
                let before: Vec<&str> = before.split_terminator('\n').collect();
                let after: Vec<&str> = lines.iter().map(String::as_str).collect();
                shown.rewritten(&before, &after);
            }
            answer["pseudocode"] = json!(lines.join("\n") + "\n");
            false
        }
        None => false,
    }
}

/// What stands for the text of a part.
enum Instead {
    Line(Place, String),
    /// The text with the names of the owner's frame.
    Text(Vec<String>),
}

/// How the part's own text is asked for.
const OWN_TEXT: &str = "// the part's own text: --assume-entry (assume_entry: true over MCP)";

fn found_in(session: &Session<'_>, layers: ReadLayers, answer: &Value) -> Option<Instead> {
    if !layers.readable
        || !answer["pseudocode"].is_string()
        || !crate::decompile::guesses::is_whole(answer)
        || (session.asked_page.borrow().as_ref()).is_some_and(|asked| asked.offset != 0)
    {
        return None;
    }
    let address = crate::annotations::present::parse_hex(&answer["address"])?;
    let (_, image) = session.kept_image().ok()?.as_ref().ok()?;
    let owner = image.part_owner(address)?;
    let pins = |answer: &Value| {
        let decompilation = &answer["decompilation"];
        let graph = (answer["graph"]["artifact_id"].as_str())
            .or_else(|| decompilation["graph_artifact_id"].as_str())?;
        Some((
            decompilation["artifact_id"].as_str()?.to_owned(),
            graph.to_owned(),
        ))
    };
    let own = pins(answer)?;
    // Sessions of their own: this one's answer is being shown.
    let mut other = Session::new(session.root, session.binary_id, session.open);
    other.cache = session.cache;
    let options = crate::onecall::DecompileOptions::default();
    let whole = crate::onecall::Subject::Address(owner);
    let theirs = pins(&crate::onecall::decompile(&other, &whole, options).ok()?)?;
    let cache = crate::onecall::IndexCache::default();
    let cache = session.cache.unwrap_or(&cache);
    let presenter = Presenter::new(session.root, session.binary_id, session.open, cache, layers);
    let read = |address: u64, (pin, graph): &(String, String)| {
        let row = RowSource {
            root: session.root,
            binary_id: session.binary_id,
            address,
            graph: Some(graph),
            pin,
        };
        let (_, texts, code) = read_row_text(&row, &presenter, true, true).ok()?;
        Some((texts, code?))
    };
    let (texts, code) = read(address, &own)?;
    let parts = Parts::from(BTreeMap::from([(address, owner)]));
    let callers = || crate::classes::propagate::caller_index(session);
    let of_owner = |owner| Some(read(owner, &theirs)?.1);
    let place = parts.printed_in(image, address, &code, of_owner, callers);
    if let Some(place) = place {
        let line = place.line(&texts, &presenter);
        return Some(Instead::Line(place, line));
    }
    let text = answer["pseudocode"].as_str()?;
    let mut lines: Vec<String> = text.split_terminator('\n').map(str::to_owned).collect();
    (parts.name_frame(image, address, &code, &mut lines, of_owner, callers))
        .then_some(Instead::Text(lines))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(status: DecompilationStatus, printed: &[u64], cited: &[u64]) -> ShownCode {
        ShownCode {
            status: Some(status),
            printed: printed.iter().copied().collect(),
            cited: cited.iter().copied().collect(),
            ..ShownCode::default()
        }
    }

    #[test]
    fn a_part_is_held_only_where_each_instruction_it_cites_is_printed() {
        use DecompilationStatus::{Complete, Partial};
        let row = (0x20, 0x30);
        let part = |status| code(status, &[], &[0x20, 0x24, 0x40]);
        let owner = |status| code(status, &[0x10, 0x20, 0x24], &[0x10, 0x20, 0x24]);
        // 0x40 is code of another row.
        assert!(owner(Complete).holds(&part(Complete), row));
        assert!(owner(Complete).holds(&part(Partial), row));
        assert!(owner(Partial).holds(&part(Partial), row));
        // A complete text does not give way to a partial one.
        assert!(!owner(Partial).holds(&part(Complete), row));
        // Cited by a line that the readable text leaves out.
        let hidden = code(Complete, &[0x10, 0x20], &[0x10, 0x20, 0x24]);
        assert!(!hidden.holds(&part(Complete), row));
        // The part's instructions are not all known: a set was cut.
        let cut = ShownCode {
            unknown: true,
            ..part(Complete)
        };
        assert!(!owner(Complete).holds(&cut, row));
        // Nothing of the row is cited: then all the text shows is asked for.
        let other = |cited: &[u64]| code(Complete, &[], cited);
        assert!(!owner(Complete).holds(&other(&[0x10, 0x40]), row));
        assert!(owner(Complete).holds(&other(&[0x10]), row));
        assert!(!owner(Complete).holds(&other(&[]), row));
    }

    /// The rows of `tests/fixtures/owner_slots`: `home` and its part, then
    /// `saves` and its part.
    #[test]
    fn code_is_all_of_a_function_only_in_its_rows() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/owner_slots/slots.dll"
        );
        let image = Image::open(std::path::Path::new(path)).unwrap();
        let parts = Parts::of(&image);
        let (home, saves) = (0x1_8000_1050, 0x1_8000_11a0);
        let all_in = |owner, instructions: &[u64]| parts.all_in(&image, owner, instructions);
        assert!(all_in(home, &[0x1_8000_1053, 0x1_8000_106f, 0x1_8000_107c]));
        assert!(all_in(saves, &[0x1_8000_11a3, 0x1_8000_11f4]));
        // One instruction of another function's, and one without a row.
        assert!(!all_in(home, &[0x1_8000_106f, 0x1_8000_11f4]));
        assert!(!all_in(home, &[0x1_8000_106f, 0x1_8000_1010]));
    }

    /// The part of `home` runs 0x48 bytes below where that is entered, so its
    /// `rsp + 8` is the `f_0` of a structure that fills the frame. Where the
    /// text is made of an instruction of `saves` too, the bytes may be those
    /// of a call from there, and `home` has no name for them.
    #[test]
    fn code_of_another_function_has_no_member_of_the_owners_frame() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/owner_slots/slots.dll"
        );
        let image = Image::open(std::path::Path::new(path)).unwrap();
        let parts = Parts::of(&image);
        let callers = CallerIndex::build(&image).map(Arc::new);
        let (home, part, saves) = (0x1_8000_1050, 0x1_8000_106f, 0x1_8000_11f4);
        let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
        let stack = |lowest| StackFacts {
            lowest,
            microsoft: true,
            ..StackFacts::default()
        };
        let owner = lines(
            "struct obj_40 {\n\
             \x20   uint32_t f_0;\n\
             \x20   uint8_t pad_4[0x3c];\n\
             } __attribute__((packed));\n\
             struct frame_home {\n\
             \x20   uint8_t pad_0[8];\n\
             \x20   struct obj_40 obj_40;\n\
             } __attribute__((packed));\n\
             void home() {\n\
             \x20   struct frame_home frame __attribute__((aligned(16))) /*~*/; /*~ 0x48 bytes from rsp - 0x48 */\n\
             \x20   uint32_t home_10[2];\n\
             \x20   g(&frame.obj_40, home_10);\n\
             }",
        );
        let shown = Arc::new(ShownCode {
            frame: OwnerFrame::read(&owner, &stack(-0x48)),
            slots: OwnerSlots::read(&owner, &stack(-0x48)),
            ..ShownCode::default()
        });
        assert!(shown.frame.is_some());
        let body = "    *(uint32_t*)(rsp + 8) = 1;";
        let named = |made_of: &[u64], body: &str| {
            let text = "// part of home: chained unwind record (observed)\nvoid sub_106f() {";
            let mut text = lines(&format!("{text}\n{body}\n}}"));
            let code = ShownCode {
                stack: Some(stack(0)),
                made_of: made_of.to_vec(),
                ..ShownCode::default()
            };
            let read = |_| Some(shown.clone());
            let callers = || callers.clone();
            parts.name_frame(&image, part, &code, &mut text, read, callers);
            text[2..text.len() - 1].join("\n")
        };
        let own = named(&[part, home], body);
        assert!(own.ends_with("\n    frame.obj_40.f_0 = 1;"), "{own}");
        assert_eq!(named(&[part, saves], body), body);
        // Nor is the array of `home` one there.
        let body = "    *(uint32_t*)(rsp + 0x58) = *(uint32_t*)(rsp + 0x58) + 1;";
        let own = named(&[part, home], body);
        assert!(own.ends_with("    home_10[0] = home_10[0] + 1;"), "{own}");
        let other = named(&[part, saves], body);
        assert!(other.ends_with("    home_10 = home_10 + 1;"), "{other}");
    }
}
