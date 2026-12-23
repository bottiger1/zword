//! Whether the files of two builds hold the same in two objects, and in the
//! objects their pointers go to.
//!
//! Numbers and texts compare as they are, a pointer by what it goes to: a
//! function by its names or its pair, data by the names its address may
//! have (see [`super::places`]). What is not known says why.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    ops::Range,
    rc::Rc,
};

use super::{
    facts::{Build, is_virtual_table},
    matcher::Pair,
    places::Taken,
    texts::{self, Texts},
    weak::whole,
};
use crate::tables::{Kind, Pointer, Word};

/// Bytes of one object that is read.
const MAX_CONTENTS: u64 = 256 * 1024;
/// Objects read behind the pointers of one.
const MAX_REACHED: usize = 1024;

pub(super) const LARGE: &str = "an object or a set of tables too large to read";
pub(super) const OUTSIDE: &str = "data of another module, or that the loader copies from one";
pub(super) const UNREAD: &str = "data that could not be read";
pub(super) const NO_SIZE: &str = "named data whose size is not known";
pub(super) const NO_NAME: &str = "a pointer to a function or to data without a name";
pub(super) const NAMES: &str = "a pointer that more than one name fits";
pub(super) const OPEN_TEXT: &str =
    "a text with other bytes behind its first zero byte, which may be of it";
pub(super) const VIRTUAL: &str = "a table of virtual functions that holds something else";
pub(super) const REACHED: &str = "what a pointer that the program can write goes to";

/// Two objects, old and new.
type Objects = (u64, u64);

/// What the files hold in two objects, their pointers' targets left out.
#[derive(Debug, Default)]
struct Compared {
    changed: bool,
    unknown: BTreeSet<&'static str>,
    /// The named data that both have a pointer to at one place, and whether
    /// the pointer may be the end of what lies before it instead.
    below: Vec<(Objects, bool)>,
}

/// What [`Contents::read`] finds of two objects.
#[derive(Debug, Default)]
pub(super) struct Found {
    /// The two objects hold something else.
    pub changed: bool,
    /// Objects behind their pointers that do.
    pub reached: Vec<Objects>,
    /// What was not compared.
    pub unknown: BTreeSet<&'static str>,
}

/// What [`Contents`] has read.
#[derive(Debug, Default)]
pub(super) struct Known {
    compared: RefCell<HashMap<Objects, Rc<Compared>>>,
    found: RefCell<HashMap<Objects, Rc<Found>>>,
}

pub(super) struct Contents<'b, 'a> {
    pub sides: [&'b Build<'a>; 2],
    /// Those of the diff, by the old function.
    pub pairs: &'b [Pair],
    pub known: &'b Known,
}

impl<'b> Contents<'b, '_> {
    /// The pair of an old function.
    pub fn pair_of(&self, old: u32) -> Option<&'b Pair> {
        let at = self
            .pairs
            .binary_search_by_key(&old, |pair| pair.old)
            .ok()?;
        Some(&self.pairs[at])
    }

    /// Whether two functions are one: by all the names of their addresses,
    /// and where they have none by a pair that is proven the same. `None`
    /// where that is not known.
    pub fn one_function(&self, old: u32, new: u32) -> Option<bool> {
        let [left, right] = [
            self.sides[0].function_names(old),
            self.sides[1].function_names(new),
        ];
        let pair = self.pair_of(old).filter(|pair| pair.new == new);
        if left.is_empty() || right.is_empty() {
            return pair.filter(|pair| pair.identical).map(|_| true);
        }
        if left.is_disjoint(&right) {
            return pair.is_none().then_some(false);
        }
        // A static function's name may be that of several.
        (left == right && pair.is_some()).then_some(true)
    }

    /// What the files hold in the objects that start at the two addresses,
    /// and behind the pointers in them.
    pub fn read(&self, objects: Objects) -> Rc<Found> {
        if let Some(known) = self.known.found.borrow().get(&objects) {
            return Rc::clone(known);
        }
        let mut out = Found::default();
        // Whether the way there is certain.
        let mut seen: HashMap<Objects, bool> = HashMap::from([(objects, true)]);
        let mut ahead = VecDeque::from([(objects, None)]);
        while let Some((at, unsure)) = ahead.pop_front() {
            let compared = self.compared(at);
            if at != objects && self.is_virtual(at) {
                if compared.changed || !compared.unknown.is_empty() {
                    out.unknown.insert(VIRTUAL);
                }
                continue;
            }
            out.unknown.extend(&compared.unknown);
            if compared.changed {
                match unsure {
                    Some(why) => _ = out.unknown.insert(why),
                    None if at == objects => out.changed = true,
                    None => out.reached.push(at),
                }
            }
            // Where the pointer goes when the program runs is not what the
            // file says.
            let writable = self.writable(at).then_some(REACHED);
            for (below, may_be_end) in &compared.below {
                let unsure = unsure.or(may_be_end.then_some(NAMES)).or(writable);
                let known = seen.get(below).copied();
                if known == Some(true) || known.is_some() && unsure.is_some() {
                    continue;
                }
                if seen.len() >= MAX_REACHED {
                    out.unknown.insert(LARGE);
                    break;
                }
                seen.insert(*below, unsure.is_none());
                ahead.push_back((*below, unsure));
            }
        }
        let out = Rc::new(out);
        self.known
            .found
            .borrow_mut()
            .insert(objects, Rc::clone(&out));
        out
    }

    pub fn writable(&self, objects: Objects) -> bool {
        self.sides[0].data.writable(objects.0) || self.sides[1].data.writable(objects.1)
    }

    fn is_virtual(&self, objects: Objects) -> bool {
        let name = self.sides[0].data.name_of(objects.0);
        name.is_some_and(|(name, _)| is_virtual_table(name))
    }

    fn compared(&self, objects: Objects) -> Rc<Compared> {
        if let Some(known) = self.known.compared.borrow().get(&objects) {
            return Rc::clone(known);
        }
        let mut out = Compared::default();
        if let Err(why) = self.compare(objects, &mut out) {
            out.unknown.insert(why);
        }
        let out = Rc::new(out);
        self.known
            .compared
            .borrow_mut()
            .insert(objects, Rc::clone(&out));
        out
    }

    fn compare(&self, objects: Objects, out: &mut Compared) -> Result<(), &'static str> {
        let object = |side: usize, start: u64| -> Result<Range<u64>, &'static str> {
            let data = &self.sides[side].data;
            let object = data
                .object_at(start)
                .filter(|object| object.start == start)
                .ok_or(NO_SIZE)?;
            // What no segment holds bytes for is zero when the program
            // starts.
            if data.is_copied(start) {
                return Err(OUTSIDE);
            }
            Ok(object)
        };
        let (old, new) = (object(0, objects.0)?, object(1, objects.1)?);
        let length = old.end - old.start;
        if length != new.end - new.start {
            out.changed = true;
            return Ok(());
        }
        if length > MAX_CONTENTS {
            return Err(LARGE);
        }
        let words = |side: usize, object: &Range<u64>| {
            let around = object.start & !7..object.end.next_multiple_of(8);
            self.sides[side].data.words(around).ok_or(UNREAD)
        };
        let (left, right) = (words(0, &old)?, words(1, &new)?);
        let whole_words =
            |object: &Range<u64>| object.start.is_multiple_of(8) && object.end.is_multiple_of(8);
        if !whole_words(&old) || !whole_words(&new) {
            // Too small or not placed for pointers.
            let bytes = |object: &Range<u64>, words: &[Word]| -> Result<Vec<u8>, &'static str> {
                if words.iter().any(|word| word.pointer.is_some()) {
                    return Err(UNREAD);
                }
                let all: Vec<u8> = words.iter().flat_map(|word| word.bytes).collect();
                let start = (object.start % 8) as usize;
                Ok(all[start..start + length as usize].to_vec())
            };
            out.changed = bytes(&old, &left)? != bytes(&new, &right)?;
            return Ok(());
        }
        for (left, right) in left.iter().zip(&right) {
            match (&left.pointer, &right.pointer) {
                (None, None) => out.changed |= left.bytes != right.bytes,
                (Some(left), Some(right)) => match self.pointers(left, right, out) {
                    Ok(same) => out.changed |= !same,
                    Err(why) => _ = out.unknown.insert(why),
                },
                _ => out.changed = true,
            }
        }
        Ok(())
    }

    /// Whether two pointers go to the same.
    fn pointers(
        &self,
        left: &Pointer,
        right: &Pointer,
        out: &mut Compared,
    ) -> Result<bool, &'static str> {
        let (old, new) = match (left, right) {
            (Pointer::To(old), Pointer::To(new)) => (*old, *new),
            (Pointer::Import(old, from), Pointer::Import(new, to)) => {
                if old.is_empty() || new.is_empty() {
                    return Err(UNREAD);
                }
                return Ok(whole(old) == whole(new) && from == to);
            }
            // A name that one build defines itself.
            (Pointer::Import(name, addend), Pointer::To(at))
            | (Pointer::To(at), Pointer::Import(name, addend)) => {
                let side = usize::from(matches!(left, Pointer::Import(..)));
                let build = self.sides[side];
                let same = match build.index.at_entry(*at) {
                    Some(function) if *addend == 0 => {
                        let names = build.function_names(function.ordinal as u32);
                        names.contains(name.as_str())
                    }
                    Some(_) => false,
                    None => {
                        let place = (whole(name).to_owned(), *addend as i64);
                        build.inside(*at).contains(&place)
                    }
                };
                return if same { Ok(true) } else { Err(NO_NAME) };
            }
        };
        let functions = [(0, old), (1, new)].map(|(side, at)| self.sides[side].index.at_entry(at));
        match functions {
            [Some(old), Some(new)] => {
                let names = [(0, old.ordinal), (1, new.ordinal)]
                    .map(|(side, ordinal)| self.sides[side].thunk(ordinal));
                if let [Some(old), Some(new)] = names {
                    return Ok(whole(old) == whole(new));
                }
                return self
                    .one_function(old.ordinal as u32, new.ordinal as u32)
                    .ok_or(NO_NAME);
            }
            [None, None] => {}
            _ => return Ok(false),
        }
        let is_text = |side: usize, pointer: &Pointer| {
            let kind = self.sides[side].data.kind(pointer);
            matches!(kind, Kind::Text | Kind::ShortText)
        };
        let holders = [(0, old), (1, new)].map(|(side, at): (usize, u64)| {
            let build = self.sides[side];
            (build.inside(at), build.holders(at, Taken::Kept))
        });
        // What has no name of its own and reads as text is one.
        let nameless = holders.each_ref().map(|holders| holders.0.is_empty());
        if nameless == [true, true] {
            if !is_text(0, left) || !is_text(1, right) {
                return Err(NO_NAME);
            }
            let same = match texts::compare(self.sides, [old, new]) {
                Texts::Same => true,
                Texts::Differ => false,
                Texts::Open => return Err(OPEN_TEXT),
            };
            // The end of a table may be where a text begins.
            return if same || holders[0].1.is_disjoint(&holders[1].1) {
                Ok(same)
            } else {
                Err(NAMES)
            };
        }
        let [(old_inside, old_all), (new_inside, new_all)] = holders;
        if old_inside.is_disjoint(&new_inside) {
            return if !old_all.is_disjoint(&new_all) {
                Err(NAMES)
            } else if nameless.contains(&true) {
                Err(NO_NAME)
            } else {
                Ok(false)
            };
        }
        // The same name: what it holds is compared too.
        let ends = |side: usize, at: u64| self.sides[side].ends(at);
        let may_be_end = !ends(0, old).is_disjoint(&ends(1, new));
        if let (Some(old), Some(new)) = (self.start(0, old), self.start(1, new)) {
            out.below.push(((old, new), may_be_end));
        }
        Ok(true)
    }

    /// Where the object starts that an address lies in.
    pub fn start(&self, side: usize, address: u64) -> Option<u64> {
        self.sides[side].start_of(address)
    }
}

/// Pairs by why something of them was not compared, with some of each.
#[derive(Debug, Default)]
pub(super) struct NotCompared {
    pub pairs: BTreeSet<u32>,
    pub why: BTreeMap<&'static str, BTreeSet<u32>>,
    /// Pairs in no row of which nothing was found and nothing left out.
    pub without: BTreeSet<u32>,
}

impl NotCompared {
    pub fn add(&mut self, pair: u32, why: &BTreeSet<&'static str>) {
        if why.is_empty() {
            self.without.insert(pair);
        }
        for why in why {
            self.pairs.insert(pair);
            self.why.entry(why).or_default().insert(pair);
        }
    }
}
