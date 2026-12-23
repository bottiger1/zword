use super::*;

const X: Form = Form::Value(1, 32);
const Y: Form = Form::Value(2, 32);
const PREDS: [Pred; 10] = [
    Pred::Eq,
    Pred::Ne,
    Pred::Ult,
    Pred::Ule,
    Pred::Ugt,
    Pred::Uge,
    Pred::Slt,
    Pred::Sle,
    Pred::Sgt,
    Pred::Sge,
];

fn cmp(pred: Pred, a: Form, b: Form) -> Relation {
    Relation::of(Form::Cmp(pred, Box::new(a), Box::new(b)), false)
}

/// What a machine compare of two `bits`-bit numbers gives, from Rust's own
/// integers.
fn compare(pred: Pred, a: i8, b: i8) -> bool {
    let (x, y) = (a as u8, b as u8);
    match pred {
        Pred::Eq => a == b,
        Pred::Ne => a != b,
        Pred::Ult => x < y,
        Pred::Ule => x <= y,
        Pred::Ugt => x > y,
        Pred::Uge => x >= y,
        Pred::Slt => a < b,
        Pred::Sle => a <= b,
        Pred::Sgt => a > b,
        Pred::Sge => a >= b,
    }
}

/// Every pair of 8-bit comparisons with constants: one gives the other only
/// if every number says so.
#[test]
fn a_comparison_gives_only_what_every_number_says() {
    let constants = [-128i8, -127, -2, -1, 0, 1, 2, 100, 126, 127];
    let x = Form::Value(1, 8);
    let mut given = 0;
    for p in PREDS {
        for c in constants {
            for q in PREDS {
                for d in constants {
                    let constant = |value: i8| Form::constant(value as u8 as u128, 8);
                    let a = cmp(p, x.clone(), constant(c));
                    let b = cmp(q, x.clone(), constant(d));
                    if implies(&a, &b) {
                        given += 1;
                        for value in i8::MIN..=i8::MAX {
                            assert!(
                                !compare(p, value, c) || compare(q, value, d),
                                "{p:?} {c} gives {q:?} {d}, but not for {value}"
                            );
                        }
                    }
                }
            }
        }
    }
    assert!(given > 1000, "{given}");
}

/// The same for two values, in either order, and for a comparison turned
/// round.
#[test]
fn a_comparison_of_two_values_gives_the_weaker_ones() {
    let (x, y) = (Form::Value(1, 8), Form::Value(2, 8));
    let numbers = [-128i8, -1, 0, 1, 127];
    for p in PREDS {
        for q in PREDS {
            for negate in [false, true] {
                let a = cmp(p, x.clone(), y.clone());
                let form = Form::Cmp(q, Box::new(y.clone()), Box::new(x.clone()));
                let b = Relation::of(form, negate);
                let holds = numbers.iter().all(|&m| {
                    numbers
                        .iter()
                        .all(|&n| !compare(p, m, n) || compare(q, n, m) != negate)
                });
                assert!(!implies(&a, &b) || holds, "{p:?} gives {q:?} {negate}");
            }
        }
    }
    assert!(implies(&cmp(Pred::Slt, X, Y), &cmp(Pred::Sgt, Y, X)));
    assert!(implies(&cmp(Pred::Slt, X, Y), &cmp(Pred::Ne, Y, X)));
    assert!(!implies(&cmp(Pred::Sle, X, Y), &cmp(Pred::Slt, X, Y)));
    assert!(!implies(&cmp(Pred::Ult, X, Y), &cmp(Pred::Slt, X, Y)));
}

/// A comparison of two widened numbers is one of the numbers, and one with a
/// constant the narrow number cannot be is left alone.
#[test]
fn a_widening_is_undone() {
    let wide = |sign, form| Form::extend(sign, 64, form);
    assert_eq!(
        cmp(Pred::Slt, wide(true, X), wide(true, Y)),
        cmp(Pred::Slt, X, Y)
    );
    assert_eq!(
        cmp(Pred::Slt, wide(false, X), wide(false, Y)),
        cmp(Pred::Ult, X, Y)
    );
    assert_ne!(
        cmp(Pred::Slt, wide(true, X), wide(false, Y)),
        cmp(Pred::Slt, X, Y)
    );
    assert_eq!(
        cmp(
            Pred::Sgt,
            wide(true, X),
            Form::constant(-1i64 as u64 as u128, 64)
        ),
        cmp(Pred::Sgt, X, Form::constant(0xffff_ffff, 32))
    );
    let beyond = cmp(Pred::Slt, wide(true, X), Form::constant(1 << 40, 64));
    assert_ne!(beyond, cmp(Pred::Slt, X, Form::constant(0, 32)));
    // The low half of a widened number is the number.
    assert_eq!(Form::extract(0, 32, wide(true, X)), X);
    assert_ne!(Form::extract(32, 32, wide(true, X)), X);
}

/// Steps by constants add up, at the width of the number.
#[test]
fn steps_add_up() {
    let step = |form, by: u128| Form::bin(BinaryOp::Add, 32, form, Form::constant(by, 32));
    let back = Form::bin(BinaryOp::Subtract, 32, step(X, 3), Form::constant(3, 32));
    assert_eq!(back, X);
    assert_eq!(step(step(X, 0xffff_ffff), 2), step(X, 1));
    assert_eq!(
        step(Form::constant(0xffff_ffff, 32), 1),
        Form::constant(0, 32)
    );
}

/// Two addresses of an image the loader moves compare as their numbers do,
/// also plus a number. Against a number an address says nothing.
#[test]
fn a_moved_address_compares_with_an_address_only() {
    let number = |value: u128| Form::constant(value, 64);
    let end = Form::bin(BinaryOp::Add, 64, Form::Address(0x4000), number(0x20));
    assert_eq!(end, Form::Address(0x4020));
    let back = Form::bin(BinaryOp::Subtract, 64, end.clone(), number(0x20));
    assert_eq!(back, Form::Address(0x4000));
    for pred in [Pred::Ne, Pred::Ult, Pred::Ule] {
        assert!(cmp(pred, back.clone(), end.clone()).always(), "{pred:?}");
    }
    assert!(!cmp(Pred::Ugt, back.clone(), end).always());
    for pred in PREDS {
        for value in [0, 0x3fff, 0x4000, 0x4001] {
            assert!(!cmp(pred, back.clone(), number(value)).always(), "{pred:?}");
            assert!(!cmp(pred, number(value), back.clone()).always(), "{pred:?}");
        }
    }
    let low = Form::extract(0, 32, back);
    assert!(!cmp(Pred::Eq, low, Form::constant(0x4000, 32)).always());
}

#[test]
fn addresses_outside_the_image_have_no_order() {
    let inside = Form::Address(0x4140);
    for number in [0x10000, 0x2_0000_0000, 1 << 63] {
        for op in [BinaryOp::Add, BinaryOp::Subtract] {
            let outside = Form::bin(op, 64, inside.clone(), Form::constant(number, 64));
            // 0x4140 + 0x10000 may lie in the image.
            let known = op == BinaryOp::Add && number == 0x10000;
            let ordered = PREDS[2..]
                .iter()
                .any(|&pred| cmp(pred, outside.clone(), inside.clone()).always());
            assert_eq!(ordered, known, "{op:?} {number:#x}");
            assert!(cmp(Pred::Ne, outside.clone(), inside.clone()).always());
            assert!(!cmp(Pred::Eq, outside, inside.clone()).always());
        }
    }
}
