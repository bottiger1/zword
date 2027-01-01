//! What a function computes from the old value of an atomic operation
//! follows the operation wherever its text prints the two, on
//! `tests/fixtures/atomic_tails`.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

/// Whether `text` names the variable `name`.
fn names(text: &str, name: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| word == name)
}

/// The end of each function is one block of the machine code: the store of
/// 16 bits, the operation, what is computed from its result, the return.
/// Every copy of it has them in that order.
#[test]
fn what_an_atomic_operation_gives_is_read_behind_it_in_every_copy() {
    let store = fixtures::Scratch::new("atomic_tails");
    let mut copied = Vec::new();
    for (function, builtin) in [
        ("swapped", "__sync_val_compare_and_swap("),
        ("swapped_value", "__sync_val_compare_and_swap("),
        ("added", "__atomic_fetch_add("),
        ("exchanged", "__atomic_exchange_n("),
    ] {
        let views = [&[][..], &["--readable"]];
        let images = ["atomic_tails/tails.so", "atomic_tails/tails_o2.so"];
        for (image, view) in images
            .iter()
            .flat_map(|image| views.map(|view| (image, view)))
        {
            let answer = exports::decompile(&store.0, image, function, view);
            let text = exports::body(&answer);
            let lines: Vec<&str> = text.lines().map(str::trim).collect();
            let mut copies = 0;
            for (at, line) in lines.iter().enumerate() {
                // The operation stands in what is computed from it.
                if line.starts_with("return ") && line.contains(builtin) {
                    assert!(
                        (lines[..at].iter()).any(|line| line.starts_with("*(uint16_t*)")),
                        "{function}: no store before the operation:\n{text}"
                    );
                    copies += 1;
                    continue;
                }
                let Some((old, _)) = line.split_once(" = ").filter(|_| line.contains(builtin))
                else {
                    continue;
                };
                let old = old.rsplit(' ').next().unwrap();
                copies += 1;
                let start = (lines[..at].iter())
                    .rposition(|line| line.starts_with("*(uint16_t*)"))
                    .expect("the store before the operation");
                let before = &lines[start..at];
                assert!(
                    !before.iter().any(|line| names(line, old)),
                    "{function}: {old} is read before the operation:\n{text}"
                );
                let end = (lines[at..].iter())
                    .position(|line| line.starts_with("return"))
                    .expect("the return behind the operation");
                assert!(
                    lines[at + 1..=at + end].iter().any(|line| names(line, old)),
                    "{function}: nothing reads {old} behind the operation:\n{text}"
                );
            }
            assert!(copies >= 1, "{function}:\n{text}");
            if copies > 1 {
                copied.push(function);
            }
        }
    }
    // (The first copy always had the right order; which ends the text copies
    // is a matter of cost.)
    copied.dedup();
    assert!(
        copied.contains(&"swapped_value") || copied.contains(&"added"),
        "{copied:?}"
    );
}

/// The machine code of each function reads the memory its operand comes
/// from once, in front of the operation; the text reads nothing behind it.
#[test]
fn an_atomic_operand_from_memory_is_not_read_again_behind_the_operation() {
    let store = fixtures::Scratch::new("atomic_operands");
    for (function, builtin) in [
        ("swap_own", "__sync_val_compare_and_swap("),
        ("add_own", "__atomic_fetch_add("),
        ("swap_volatile", "__sync_val_compare_and_swap("),
        ("swap_other", "__sync_val_compare_and_swap("),
        ("swap_far", "__sync_val_compare_and_swap("),
    ] {
        for view in [&[][..], &["--readable"]] {
            let answer = exports::decompile(&store.0, "atomic_tails/operands.so", function, view);
            let text = exports::body(&answer);
            let (_, statements) = text.split_once("{\n").expect("the header");
            let (before, behind) = statements.split_once(builtin).expect("the operation");
            let (arguments, behind) = behind.split_once(';').unwrap();
            // The destination itself is `&*p`, or a pointer's name.
            let reads = |text: &str| text.replace("&*", "").matches('*').count();
            let casts = |text: &str| text.matches("*)").count();
            let loads = |text: &str| reads(text) - casts(text);
            assert_eq!(loads(before), 1, "{function}:\n{text}");
            assert_eq!(loads(arguments), 0, "{function}:\n{text}");
            assert_eq!(loads(behind), 0, "{function}:\n{text}");
        }
    }
}
