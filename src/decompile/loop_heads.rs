//! A jump into the loop that begins the other arm of an `if` (the
//! `--readable` view).
//!
//! `if (n == 0) n = 4; while (n < want) n *= 2;` comes out of g++ -O2 with
//! the ways of the first test apart, and the layout has a jump from the one
//! into the loop of the other:
//!
//! ```c
//! if (n != 0) {
//!     do { L: n *= 2; } while (want > n);
//!     R
//! } else if (want <= 4) { Q } else { n = 4; goto L; }
//! ```
//!
//! What runs in front of the loop goes there, under the test that led to it:
//!
//! ```c
//! if (n == 0 && want <= 4) { Q } else {
//!     if (n == 0) n = 4;
//!     do { n *= 2; } while (want > n);
//!     R
//! }
//! ```
//!
//! Without a test in the middle the `if` holds the statements of the jumping
//! arm alone, and the loop stands behind it.
//!
//! No statement is written twice. The first test is, and only where it
//! compares one variable of the function whose address nobody takes, with no
//! load and no call, and where the middle test changes nothing. The loop has
//! to be entered at the first statement of its body without a test: a `do`,
//! or a `while (true)`.

use super::equal_ends::one_line;
use super::jump_tests::{any_of, both, condition, find_ifs, kind_of, opposed, reads_only};
use super::tail_copies::{
    Item, Kind, Path, declares, find_label, jump, jumps_to, list_at, list_at_mut,
};
use super::tests_again::plain_variable;
use super::truth::Bools;

/// Jumps taken out of one function.
const MAX_ROUNDS: usize = 64;

/// Take the jumps into a loop of the other arm out of `tree`. `own` are the
/// names of the function's parameters. Whether there was any.
pub(super) fn apply(tree: &mut Vec<Item>, own: &[String], bools: &Bools) -> bool {
    let mut changed = false;
    for _ in 0..MAX_ROUNDS {
        let mut ifs = Vec::new();
        find_ifs(tree, &mut Vec::new(), &mut ifs);
        let next = (ifs.iter()).find_map(|(path, index)| entered(tree, path, *index, own, bools));
        let Some((path, index, new, label)) = next else {
            break;
        };
        let Some(list) = list_at_mut(tree, &path) else {
            break;
        };
        list.splice(index..=index, new);
        if !jumps_to(tree, &label, 1)
            && let Some((home, at)) = find_label(tree, &mut Vec::new(), &label)
            && let Some(list) = list_at_mut(tree, &home)
        {
            list.remove(at);
        }
        changed = true;
    }
    changed
}

/// The label in front of the first statement of the loop `list` begins with,
/// which control reaches from the head without a test.
fn loop_label(list: &[Item]) -> Option<&str> {
    let Item::Block {
        kind: Kind::Loop,
        head,
        body,
        ..
    } = list.first()?
    else {
        return None;
    };
    match body.first()? {
        Item::Label(label) if ["do", "while (true)"].contains(&head.as_str()) => Some(label),
        _ => None,
    }
}

/// What `list` runs before its last statement, a jump to `label`.
fn before_jump<'a>(list: &'a [Item], label: &str) -> Option<&'a [Item]> {
    let (Item::Line(last), before) = list.split_last()? else {
        return None;
    };
    // (A label may have jumps of its own; they would lead under the test.)
    let plain = !before
        .iter()
        .any(|item| matches!(item, Item::Label(_) | Item::Case(_)));
    (jump(last) == Some(label) && plain).then_some(before)
}

type Entered = (Path, usize, Vec<Item>, String);

/// What stands for the `if` at `index` of the list at `path`.
fn entered(
    tree: &Vec<Item>,
    path: &Path,
    index: usize,
    own: &[String],
    bools: &Bools,
) -> Option<Entered> {
    let Item::If {
        head,
        then_,
        else_: Some(else_),
        chained,
        ..
    } = &list_at(tree, path)[index]
    else {
        return None;
    };
    let kinds = |name: &str| kind_of(tree, path, index, name, Some(bools));
    let test = condition(head)?;
    // The way that does not begin with the loop, and the test that leads there.
    let turned = opposed(test, &kinds)?;
    let (ahead, other, label, away) = match (loop_label(then_), loop_label(else_)) {
        (Some(label), None) => (then_, else_, label, condition(&turned)?),
        (None, Some(label)) => (else_, then_, label, test),
        _ => return None,
    };
    let guarded = |before: &[Item]| -> Option<Vec<Item>> {
        let mut list = Vec::new();
        if !before.is_empty() {
            let head = format!("if ({away})");
            list.push(Item::If {
                short: one_line(&head, before),
                head,
                then_: before.to_vec(),
                else_: None,
                chained: false,
            });
        }
        list.extend_from_slice(ahead);
        Some(list)
    };
    let new = if let Some(before) = before_jump(other, label) {
        // What the arm declares would be declared around the `if`.
        if ahead.iter().any(|item| !declares(item).is_empty()) {
            return None;
        }
        guarded(before)?
    } else {
        let [
            Item::If {
                head: middle,
                then_: one,
                else_: Some(two),
                ..
            },
        ] = other.as_slice()
        else {
            return None;
        };
        let middle = condition(middle)?;
        let (before, head, first) = match (before_jump(one, label), before_jump(two, label)) {
            (None, Some(before)) => (before, both(away, middle, &kinds)?, Some(one)),
            (Some(before), None) => {
                let head = any_of(&[(away, false), (middle, true)], &kinds)?;
                (before, head, None)
            }
            _ => return None,
        };
        if !before.is_empty()
            && !(reads_only(middle) && plain_variable(tree, path, index, away, own))
        {
            return None;
        }
        let list = guarded(before)?;
        let (then_, else_) = match first {
            Some(first) => (first.clone(), list),
            None => (list, two.clone()),
        };
        vec![Item::If {
            head,
            then_,
            else_: Some(else_),
            short: false,
            chained: *chained,
        }]
    };
    Some((path.clone(), index, new, label.to_owned()))
}

#[cfg(test)]
#[path = "loop_heads_tests.rs"]
mod tests;
