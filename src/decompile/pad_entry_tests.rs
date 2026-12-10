use std::collections::{BTreeMap, BTreeSet};

use super::*;

fn named(name: &str, offset: i64) -> Held {
    Held::Named {
        name: name.to_owned(),
        offset,
        converted: false,
        pointee: None,
    }
}

/// Only a pointer to an unsigned integer type reads through as the text
/// reads it: `p[k]` has the type the routine's own load spells.
#[test]
fn pointers_to_unsigned_integers_have_elements() {
    assert_eq!(pointee("uint64_t *"), Some(64));
    assert_eq!(pointee("uint32_t *"), Some(32));
    assert_eq!(pointee("uint8_t *"), Some(8));
    assert_eq!(pointee("int32_t *"), None);
    assert_eq!(pointee("struct s_1000_1 *"), None);
    assert_eq!(pointee("uint64_t"), None);
}

#[test]
fn calls_that_agree_join_and_disagreeing_registers_drop() {
    let observed = BTreeMap::from([
        (
            0x10,
            vec![
                ("rsp".to_owned(), Held::Frame(-0x20)),
                ("rbx".to_owned(), named("rdi", 0)),
                ("rbp".to_owned(), Held::Frame(-0x10)),
            ],
        ),
        (
            0x20,
            vec![
                ("rsp".to_owned(), Held::Frame(-0x20)),
                ("rbx".to_owned(), named("v2", 0)),
                ("rbp".to_owned(), Held::Frame(-0x10)),
            ],
        ),
    ]);
    assert_eq!(
        join(&observed, &[0x10, 0x20]),
        Some(vec![
            ("rsp".to_owned(), Held::Frame(-0x20)),
            ("rbp".to_owned(), Held::Frame(-0x10)),
        ])
    );
    assert_eq!(join(&observed, &[0x10]).map(|joined| joined.len()), Some(3));
}

#[test]
fn a_call_with_nothing_recorded_joins_nothing() {
    let observed = BTreeMap::from([(0x10, vec![("rsp".to_owned(), Held::Frame(-8))])]);
    assert_eq!(join(&observed, &[0x10, 0x30]), None);
    assert_eq!(join(&observed, &[]), None);
}

#[test]
fn an_entry_without_a_name_keeps_the_rest() {
    let entry = Entry {
        registers: vec![
            ("rsp".to_owned(), Held::Frame(-0x18)),
            ("rbx".to_owned(), named("rdx", 0)),
            ("r12".to_owned(), named("v3", 8)),
        ],
        var_number_base: 4,
    };
    assert_eq!(
        entry.names(),
        BTreeSet::from(["rdx".to_owned(), "v3".to_owned()])
    );
    let fewer = entry.without(&BTreeSet::from(["rdx".to_owned()]));
    assert_eq!(fewer.registers.len(), 2);
    assert_eq!(fewer.names(), BTreeSet::from(["v3".to_owned()]));
}

/// The unwinder enters a pad with the stack pointer the call leaves plus
/// the stack-argument bytes its unwind row states; unknown bytes leave the
/// stack pointer undescribed and the other registers as they are.
#[test]
fn a_pad_entered_past_pushed_arguments_has_them_popped() {
    let held = vec![
        ("rsp".to_owned(), Held::Frame(-0x28)),
        ("rbx".to_owned(), Held::Frame(-0x10)),
    ];
    let mut popped = held.clone();
    at_pad(&mut popped, Some(16));
    assert_eq!(
        popped,
        vec![
            ("rsp".to_owned(), Held::Frame(-0x18)),
            ("rbx".to_owned(), Held::Frame(-0x10)),
        ]
    );
    let mut same = held.clone();
    at_pad(&mut same, Some(0));
    assert_eq!(same, held);
    let mut unknown = held.clone();
    at_pad(&mut unknown, None);
    assert_eq!(unknown, vec![("rbx".to_owned(), Held::Frame(-0x10))]);
}
