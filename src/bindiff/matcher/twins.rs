//! Which changed pairs are proven to be one function in both builds.
//!
//! Functions of the same instructions (twins) differ in the data they read
//! and the functions they call. A structural pair of one of them is the
//! choice of its callers, or of its neighbours. Where such a pair is
//! changed, a call to it says one of two things: the function was edited,
//! or the call goes to another of the twins now. Only what the functions
//! hold themselves tells these apart.

use std::cell::OnceCell;
use std::collections::HashMap;

use super::{
    CUT, DataMap, DeepKeys, KeyContext, MAX_DEPTH, Pair, QUALIFIERS, Side, UNPROVEN, basis, source,
    twinned_pairs,
};

/// Most twins of one pair that are compared. A pair of more is not proven.
const MAX_TWINS: usize = 128;

/// Tags of what a function holds besides its references, where no key has
/// them.
const CONSTANT: u8 = 0xfe;
const OPERANDS: u8 = 0xff;

/// The tag of a text's key.
const TEXT: u8 = 4;

/// What a function holds that says which function it is.
struct Own {
    /// All of it, in order.
    held: Held,
    /// The key of each reference, in the order of the code; `None` for one
    /// that is not proven, but for a text: what is read of it up to its NUL
    /// is known, whatever lies behind that.
    references: Vec<Option<(u8, u64)>>,
    /// The operands and constants.
    numbers: Held,
}

type Held = Vec<(u8, u64)>;

impl Own {
    /// Whether two functions are proven to hold something else. A reference
    /// that is not proven in one of them says nothing.
    fn differs(&self, other: &Self) -> bool {
        let pairs = self.references.iter().zip(&other.references);
        self.numbers != other.numbers
            || self.references.len() != other.references.len()
            || pairs
                .filter_map(|(left, right)| left.zip(*right))
                .any(|(left, right)| left != right)
    }
}

/// What is left to ask of a changed pair.
enum Rivals {
    /// A twin holds as much of what the other function of the pair holds as
    /// its partner does, or the twins are too many.
    Open,
    /// The pair is proven while each of these pairs, by index, is identical.
    Paired(Vec<u32>),
}

/// The pairs chosen among twins, and what is known of each.
pub(super) struct Twins<'s, 'a> {
    sides: [&'s Side<'a>; 2],
    partners: [&'s [Option<u32>]; 2],
    /// Per pair, whether twins were there to choose from.
    chosen: Vec<bool>,
    /// The functions of each code that a chosen pair has.
    alike: [HashMap<u64, Vec<u32>>; 2],
    /// By function, from [`Self::own`].
    own: [Vec<OnceCell<Own>>; 2],
    deep: [DeepKeys; 2],
    rivals: Vec<OnceCell<Rivals>>,
    use_names: bool,
}

impl<'s, 'a> Twins<'s, 'a> {
    pub(super) fn new(
        sides: [&'s Side<'a>; 2],
        partners: [&'s [Option<u32>]; 2],
        pairs: &[Pair],
        use_names: bool,
    ) -> Self {
        let rows: Vec<(u32, u32, u32, u8)> = (0..)
            .zip(pairs)
            // The slot of a class says which function it is.
            .filter(|(_, pair)| pair.sources & source::SLOT == 0)
            .map(|(at, pair)| (at, pair.old, pair.new, pair.basis))
            .collect();
        let mut chosen = vec![false; pairs.len()];
        let mut alike = [HashMap::new(), HashMap::new()];
        for at in twinned_pairs(&sides[0].resolver, &sides[1].resolver, &rows) {
            let pair = &pairs[at as usize];
            chosen[at as usize] = true;
            for code in [
                sides[0].resolver.codes().hashes[pair.old as usize],
                sides[1].resolver.codes().hashes[pair.new as usize],
            ] {
                for functions in &mut alike {
                    functions.entry(code).or_insert_with(Vec::new);
                }
            }
        }
        for (side, functions) in sides.iter().zip(&mut alike) {
            for (ordinal, code) in (0..).zip(&side.resolver.codes().hashes) {
                if let Some(list) = functions.get_mut(code) {
                    list.push(ordinal);
                }
            }
        }
        Self {
            sides,
            partners,
            chosen,
            alike,
            own: sides.map(|side| (0..side.len()).map(|_| OnceCell::new()).collect()),
            deep: [(0, 1), (1, 0)].map(|(side, other)| {
                let other = &sides[other].resolver;
                DeepKeys::unplaced(sides[side].resolver.lasting_objects(other))
            }),
            rivals: pairs.iter().map(|_| OnceCell::new()).collect(),
            use_names,
        }
    }

    /// Whether a changed pair may be two functions, as far as `pairs` are
    /// compared: a twin of either could as well be the other's partner. It
    /// could not where
    ///
    /// - the two functions of the pair have all in common that it shares with
    ///   the one it would be paired with, and something more; or
    /// - the twin and a partner of its own have; or
    /// - the twin is identical with a partner of its own, and proven to hold
    ///   something else than the one it would be paired with.
    pub(super) fn is_open(&self, at: usize, pairs: &[Pair], map: &DataMap) -> bool {
        let pair = &pairs[at];
        if !self.chosen[at] || pair.identical || pair.same_code {
            return false;
        }
        match self.rivals[at].get_or_init(|| self.rivals_of(pair, pairs, map)) {
            Rivals::Open => true,
            Rivals::Paired(rivals) => rivals.iter().any(|rival| !pairs[*rival as usize].identical),
        }
    }

    /// The same of a pair not compared yet, where its instructions alone say
    /// that it is changed, and no other pair has a say.
    pub(super) fn is_open_from_the_start(&self, at: usize, pairs: &[Pair], map: &DataMap) -> bool {
        let pair = &pairs[at];
        let [old, new] = self.sides;
        self.chosen[at]
            && old.resolver.codes().hashes[pair.old as usize]
                != new.resolver.codes().hashes[pair.new as usize]
            && old.thunk[pair.old as usize].is_none()
            && new.thunk[pair.new as usize].is_none()
            && matches!(
                self.rivals[at].get_or_init(|| self.rivals_of(pair, pairs, map)),
                Rivals::Open
            )
    }

    fn rivals_of(&self, pair: &Pair, pairs: &[Pair], map: &DataMap) -> Rivals {
        let members = [pair.old, pair.new];
        let mut codes = [
            self.sides[0].resolver.codes().hashes[pair.old as usize],
            self.sides[1].resolver.codes().hashes[pair.new as usize],
        ]
        .to_vec();
        codes.dedup();
        let count: usize = codes
            .iter()
            .flat_map(|code| self.alike.iter().map(|functions| functions[code].len()))
            .sum();
        if count > MAX_TWINS {
            return Rivals::Open;
        }
        let own = |side: usize, ordinal: u32| self.own(side, ordinal, pairs, map);
        let (left, right) = (own(0, pair.old), own(1, pair.new));
        let shared = common(&left.held, &right.held);
        let mut paired = Vec::new();
        for side in [0, 1] {
            // What a twin of one build is compared with: the function of
            // the other build.
            let other = [right, left][side];
            for twin in codes.iter().flat_map(|code| &self.alike[side][code]) {
                if *twin == members[side] {
                    continue;
                }
                let held = own(side, *twin);
                let of_twin = common(&held.held, &other.held);
                if is_part(&of_twin, &shared) {
                    continue;
                }
                let Some(at) = self.partners[side][*twin as usize] else {
                    return Rivals::Open;
                };
                let partner = &pairs[at as usize];
                let partner = own(1 - side, [partner.new, partner.old][side]);
                if is_part(&of_twin, &common(&held.held, &partner.held)) {
                    continue;
                }
                if !held.differs(other) {
                    return Rivals::Open;
                }
                paired.push(at);
            }
        }
        Rivals::Paired(paired)
    }

    /// The operands and constants of a function, and the key of each
    /// reference, whatever the callers of any function say: a function it
    /// names is its pair where a name, an import or code of its own made
    /// that, and otherwise what its code and data hold. Where writable
    /// data lies is no evidence, but for its name (see
    /// [`super::Resolver::is_told_by_name`]): one variable lies where
    /// another lay as soon as something before it grew or went.
    fn own(&self, side: usize, ordinal: u32, pairs: &[Pair], map: &DataMap) -> &Own {
        self.own[side][ordinal as usize].get_or_init(|| {
            let of = self.sides[side];
            let function = &of.features.functions[ordinal as usize];
            let by_callers = |at: u32| {
                !matches!(
                    pairs[at as usize].basis,
                    basis::NAME | basis::IMPORT_THUNK | basis::EXACT_CODE
                )
            };
            let context = KeyContext {
                resolver: &of.resolver,
                pair_of: &|callee| {
                    self.partners[side][callee as usize].filter(|at| !by_callers(*at))
                },
                name_of: &|callee| of.name_key(callee, self.use_names),
                use_names: self.use_names,
                map,
                is_old: side == 0,
                deep: &self.deep[side],
                slot_only: &|_| false,
                group_key: &|_| None,
                dependent: &|_| false,
            };
            // Of a function it names, the code and what that refers to, and
            // no deeper.
            let keys = context.keys_at(
                of.identities(ordinal),
                of.features.references_of(function),
                MAX_DEPTH - 1,
            );
            let references: Vec<Option<(u8, u64)>> = keys
                .iter()
                .map(|(tag, key)| {
                    let proven = tag & (UNPROVEN | CUT) == 0;
                    let tag = tag & !QUALIFIERS;
                    (proven || tag == TEXT).then_some((tag, *key))
                })
                .collect();
            // What holds the same speaks for a pair, though it may not be
            // all that the code reads.
            let alike = keys
                .iter()
                .filter(|(tag, _)| tag & CUT == 0)
                .map(|(tag, key)| (tag & !QUALIFIERS, *key));
            let constants = of.features.constants_of(function);
            let mut numbers: Held = constants.iter().map(|value| (CONSTANT, *value)).collect();
            numbers.push((OPERANDS, function.strict_hash));
            let mut held: Held = references.iter().flatten().copied().collect();
            held.extend(numbers.iter().copied().chain(alike));
            held.sort_unstable();
            held.dedup();
            Own {
                held,
                references,
                numbers,
            }
        })
    }
}

/// What two lists in order have in common.
fn common(left: &[(u8, u64)], right: &[(u8, u64)]) -> Held {
    let held = |one: &&(u8, u64)| right.binary_search(one).is_ok();
    left.iter().filter(held).copied().collect()
}

/// Whether all of one such list is in another that has more.
fn is_part(less: &[(u8, u64)], more: &[(u8, u64)]) -> bool {
    less.len() < more.len() && common(less, more).len() == less.len()
}
