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

/// A pad that calls nothing and reaches the frame through `rbp`
/// (`mov rax, [rbp - 0x10]; jmp ..`) does not name the stack pointer. It is
/// given one all the same, which its frame accesses count from, and leaves it
/// and `rbp` as it was given them to the routine it goes on in.
#[test]
fn a_pad_that_does_not_name_the_stack_pointer_has_its_place_in_the_frame() {
    use crate::decompile::rules::tests::Sketch;
    let mut sketch = Sketch::new();
    let rbp = sketch.int(64);
    let Op::LiveIn(var) = sketch.function.values[rbp as usize].op else {
        unreachable!("an entry value");
    };
    sketch.function.vars[usize::from(var)].variable = Variable::Register {
        root: "rbp".to_owned(),
    };
    let mem = sketch.memory();
    let below = sketch.k((-0x10_i64) as u128, 64);
    let addr = sketch.bin(BinaryOp::Add, rbp, below, 64);
    let read = sketch.op(Op::Load { mem, addr }, 64);
    sketch.terminate(
        0,
        Terminator::Unrecovered {
            target: Some(0x6000),
            targets: Vec::new(),
            values: vec![(RetLoc::Preserved(var), rbp), (RetLoc::Live(var), read)],
        },
    );
    sketch
        .function
        .routine_exits
        .push((0x6000, "landing_pad_6000".to_owned()));
    let mut function = sketch.finish();
    let entry = |registers: Vec<(String, Held)>| Entry {
        registers,
        var_number_base: 0,
    };
    // Nothing it names is described: it stays as it was.
    let vars = function.vars.len();
    let stack = ("rsp".to_owned(), Held::Frame(-0x118));
    assert!(!apply(&mut function, &entry(vec![stack.clone()])));
    assert_eq!(function.vars.len(), vars);

    let entry = entry(vec![stack.clone(), ("rbp".to_owned(), Held::Frame(-8))]);
    assert!(apply(&mut function, &entry));
    let sp = register(&function, "rsp").unwrap();
    let Op::Load { addr, .. } = function.values[read as usize].op else {
        unreachable!("the load");
    };
    assert_eq!(
        super::super::calls::entry_stack_offset_through(&function, addr, sp),
        Some(-0x18)
    );
    let left = &exits(&function, Some(&entry))[&0x6000];
    assert!(left.contains(&stack), "{left:?}");
    assert!(
        left.contains(&("rbp".to_owned(), Held::Frame(-8))),
        "{left:?}"
    );
}
