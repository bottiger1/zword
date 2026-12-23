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
    for (function, builtin, least) in [
        ("swapped", "__sync_val_compare_and_swap(", 2),
        ("swapped_value", "__sync_val_compare_and_swap(", 2),
        ("added", "__atomic_fetch_add(", 2),
        ("exchanged", "__atomic_exchange_n(", 1),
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
            // (The first copy always had the right order.)
            assert!(copies >= least, "{function}:\n{text}");
        }
    }
}
