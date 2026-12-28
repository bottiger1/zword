//! Which part of which function a funclet is: the code MSVC compiles from a
//! `catch` or `__finally` block, the filter of an `__except`, or what runs
//! when an exception leaves a scope of it. The handler data of the
//! function's unwind row names it (x64 PE images).

use std::collections::{BTreeMap, BTreeSet};

use crate::analysis::PeCatchClause;
use crate::handled_code::{CATCH, CATCH_ALL, Step};
use crate::image::Image;

/// The part of a function a funclet is the code of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Part {
    Catch,
    Cleanup,
    Finally,
    Filter,
    /// A function of its own that a record names with the object it takes.
    Destructor,
}

/// The funclets of an image, by address, with every function whose handler
/// data names one and the part it names it as.
pub(crate) type Funclets = BTreeMap<u64, BTreeSet<(u64, Part)>>;

/// The one function the funclet at `address` is a part of, and the part.
///
/// The rows of the funclets of a function have handler data of their own,
/// often the function's: a funclet named by another is a part of the
/// function that one is a part of. `None` where several functions share the
/// code, or it is several parts.
fn part_of(funclets: &Funclets, address: u64) -> Option<(u64, Part)> {
    let named = funclets.get(&address)?;
    let part = named.first()?.1;
    if named.iter().any(|&(_, other)| other != part) {
        return None;
    }
    let mut seen = BTreeSet::from([address]);
    let mut pending: Vec<u64> = named.iter().map(|&(owner, _)| owner).collect();
    let mut functions = BTreeSet::new();
    while let Some(owner) = pending.pop() {
        match funclets.get(&owner) {
            None => {
                functions.insert(owner);
            }
            Some(owners) => {
                if seen.insert(owner) {
                    pending.extend(owners.iter().map(|&(owner, _)| owner));
                }
            }
        }
    }
    match functions.into_iter().collect::<Vec<_>>()[..] {
        [function] => Some((function, part)),
        _ => None,
    }
}

/// What a funclet is, as the readable view says it before the declaration.
pub(crate) fn told(image: &Image, address: u64) -> Option<String> {
    let funclets = image.pe_x64_funclets()?;
    let (function, part) = part_of(funclets, address)?;
    let of = format!("sub_{function:x}");
    Some(match part {
        Part::Catch => {
            let owners = funclets[&address].iter().map(|&(owner, _)| owner);
            match caught(image, address, owners) {
                Some(caught) => format!("The catch ({caught}) block of {of}"),
                None => format!("A catch block of {of}"),
            }
        }
        Part::Cleanup => format!("Run when an exception leaves a scope of {of}"),
        Part::Finally => format!("A __finally block of {of}"),
        Part::Filter => format!("The filter of an __except of {of}"),
        Part::Destructor => return None,
    })
}

/// What the catch block at `address` catches, where the handler data of
/// every one of `owners` that can be read says the same.
fn caught(image: &Image, address: u64, owners: impl Iterator<Item = u64>) -> Option<String> {
    let owners: Vec<u64> = owners.collect();
    let name = |descriptor| crate::bindiff::type_name(image, descriptor);
    let read = image.pe_x64_handled_code(&owners, &name).ok()?;
    let mut found = BTreeSet::new();
    for code in read.into_iter().flatten().flatten() {
        for state in &code.states {
            found.extend(clauses(state, address));
        }
    }
    let mut found = found.into_iter();
    found.next().filter(|_| found.next().is_none())
}

/// What the clauses of `state` whose handler is the code at `address` catch.
/// The code of a handler comes before the addresses it goes on at.
fn clauses(state: &[Step], address: u64) -> Vec<String> {
    let mut found = Vec::new();
    let mut clause: Option<PeCatchClause> = None;
    for step in state {
        match step {
            &Step::Handler(kind @ (CATCH | CATCH_ALL), qualifiers) => {
                clause = Some(PeCatchClause {
                    catch_all: kind == CATCH_ALL,
                    type_descriptor: None,
                    type_name: None,
                    qualifiers,
                });
            }
            Step::Handler(..) => clause = None,
            Step::Type(name) => {
                if let Some(clause) = &mut clause {
                    clause.type_name = Some(name.clone());
                }
            }
            Step::Number(_) => {}
            Step::Code(at) => {
                if let Some(clause) = clause.take()
                    && *at == address
                {
                    found.push(match clause.catch_all {
                        true => "...".to_owned(),
                        false => crate::decompile::try_regions::pe_type_text(Some(&clause)),
                    });
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(rows: &[(u64, u64, Part)]) -> Funclets {
        let mut funclets = Funclets::new();
        for &(address, owner, part) in rows {
            funclets.entry(address).or_default().insert((owner, part));
        }
        funclets
    }

    #[test]
    fn a_funclet_belongs_to_the_function_its_rows_lead_to() {
        // The catch at 0x20 has the FuncInfo of its function 0x10, as FH3
        // gives it, and the clean-up at 0x30 is named by the catch alone.
        let funclets = named(&[
            (0x20, 0x10, Part::Catch),
            (0x20, 0x20, Part::Catch),
            (0x30, 0x20, Part::Cleanup),
        ]);
        assert_eq!(part_of(&funclets, 0x20), Some((0x10, Part::Catch)));
        assert_eq!(part_of(&funclets, 0x30), Some((0x10, Part::Cleanup)));
        assert_eq!(part_of(&funclets, 0x10), None);
    }

    #[test]
    fn code_several_functions_share_is_no_part_of_one() {
        let funclets = named(&[
            (0x20, 0x10, Part::Cleanup),
            (0x20, 0x18, Part::Cleanup),
            (0x30, 0x10, Part::Cleanup),
            (0x30, 0x10, Part::Catch),
            (0x40, 0x40, Part::Catch),
        ]);
        assert_eq!(part_of(&funclets, 0x20), None);
        assert_eq!(part_of(&funclets, 0x30), None);
        assert_eq!(part_of(&funclets, 0x40), None);
    }

    #[test]
    fn a_catch_names_what_its_own_clause_takes() {
        let state = [
            Step::Handler(CATCH, 8 | 1),
            Step::Type(".?AVFault@@".to_owned()),
            Step::Number(0x30),
            Step::Code(0x20),
            Step::Code(0x14),
            Step::Handler(CATCH_ALL, 0),
            Step::Code(0x28),
            Step::Code(0x20),
        ];
        assert_eq!(clauses(&state, 0x20), ["const Fault&"]);
        assert_eq!(clauses(&state, 0x28), ["..."]);
        assert_eq!(clauses(&state, 0x14), Vec::<String>::new());
    }
}
