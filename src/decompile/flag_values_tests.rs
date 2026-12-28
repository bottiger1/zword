//! What is expected is what the conditions of the processor say of the flags
//! of `cmp a, b` (a - b) and `test a, b` (a & b) at the width of the operands.

use super::apply;

#[track_caller]
fn becomes(before: &str, after: &str) {
    let function = |body: &str| -> Vec<String> {
        (std::iter::once("void f(void) {"))
            .chain(body.lines().skip(1))
            .chain(["}"])
            .map(str::to_owned)
            .collect()
    };
    let mut lines = function(before);
    apply(&mut lines);
    assert_eq!(lines.join("\n"), function(after).join("\n"));
}

#[test]
fn the_flags_of_one_of_two_comparisons_are_a_bool() {
    becomes(
        "
    uint32_t v1, v2;
    flags_t v6, v7;
    v6 = __flags_x86_subtract_subtract32(v1, v2);
    while (!__x86_cond_ae(v6)) {
        g(v1);
        v6 = __flags_x86_subtract_subtract32(v2 + 1u, 0x80);
    }
    h(v7);",
        "
    uint32_t v1, v2;
    flags_t v7;
    bool v6;
    v6 = v1 < v2;
    while (v6) {
        g(v1);
        v6 = (uint32_t)(v2 + 1u) < 0x80;
    }
    h(v7);",
    );
}

/// The one test of `v1`, `code`, after `value`.
#[track_caller]
fn one(value: &str, code: &str, after: &str) {
    becomes(
        &format!(
            "
    flags_t v1 = {value};
    if (__x86_cond_{code}(v1)) g();"
        ),
        &format!(
            "
    bool v1 = {after};
    if (v1) g();"
        ),
    );
}

#[test]
fn each_condition_reads_the_width_and_the_sign_it_tests() {
    let less = "__flags_x86_subtract_subtract16(a, b)";
    one(less, "e", "(uint16_t)a == (uint16_t)b");
    one(less, "ne", "(uint16_t)a != (uint16_t)b");
    one(less, "b", "(uint16_t)a < (uint16_t)b");
    one(less, "ae", "(uint16_t)a >= (uint16_t)b");
    one(less, "be", "(uint16_t)a <= (uint16_t)b");
    one(less, "a", "(uint16_t)a > (uint16_t)b");
    one(less, "l", "(int16_t)a < (int16_t)b");
    one(less, "ge", "(int16_t)a >= (int16_t)b");
    one(less, "le", "(int16_t)a <= (int16_t)b");
    one(less, "g", "(int16_t)a > (int16_t)b");
    let both = "__flags_x86_logic_and8(f(1), 4)";
    one(both, "e", "((uint8_t)f(1) & 4) == 0");
    one(both, "ne", "((uint8_t)f(1) & 4) != 0");
    one(both, "s", "(int8_t)((uint8_t)f(1) & 4) < 0");
    one(both, "g", "(int8_t)((uint8_t)f(1) & 4) > 0");
    // A call runs twice as before.
    let calls = "__flags_x86_logic_and8(f(1), f(1))";
    one(calls, "ne", "((uint8_t)f(1) & (uint8_t)f(1)) != 0");
    one("__flags_x86_logic_and64(a, a)", "le", "(int64_t)a <= 0");
}

#[test]
fn a_literal_keeps_its_value_at_the_width() {
    // 0xff is -1 as a signed byte and 0xff as an unsigned one.
    let byte = "__flags_x86_subtract_subtract8(a, 0xff)";
    one(byte, "l", "(int8_t)a < (int8_t)0xff");
    one(byte, "b", "(uint8_t)a < 0xff");
    one(
        "__flags_x86_subtract_subtract32(a, 0x7fffffff)",
        "g",
        "(int32_t)a > 0x7fffffff",
    );
    one(
        "__flags_x86_subtract_subtract8(a, 0x1ff)",
        "e",
        "(uint8_t)a == (uint8_t)0x1ff",
    );
}

#[test]
fn a_read_of_the_type_that_is_compared_has_no_cast() {
    let read = "__flags_x86_subtract_subtract8(*(uint8_t*)(a + 1), *(uint8_t*)(b)[2])";
    one(
        read,
        "e",
        "*(uint8_t*)(a + 1) == (uint8_t)*(uint8_t*)(b)[2]",
    );
    one(
        read,
        "l",
        "(int8_t)*(uint8_t*)(a + 1) < (int8_t)*(uint8_t*)(b)[2]",
    );
}

#[test]
fn an_operand_of_the_type_that_is_compared_has_no_cast() {
    becomes(
        "
    int32_t v2 = f(1);
    uint32_t *v3 = f(2);
    flags_t v1 = __flags_x86_subtract_subtract32(v2, v3);
    flags_t v4 = __flags_x86_subtract_subtract32(v2, 7);
    if (__x86_cond_b(v1) || __x86_cond_l(v4)) g();",
        "
    int32_t v2 = f(1);
    uint32_t *v3 = f(2);
    bool v1 = (uint32_t)v2 < (uint32_t)v3;
    bool v4 = v2 < 7;
    if (v1 || v4) g();",
    );
}

#[test]
fn a_condition_and_its_opposite_are_one_bool() {
    becomes(
        "
    flags_t v1 = __flags_x86_subtract_subtract32(a, 3);
    if (__x86_cond_l(v1)) g();
    if (!__x86_cond_ge(v1)) g();
    if (b == 1 && !__x86_cond_l(v1)) g();",
        "
    bool v1 = (int32_t)a < 3;
    if (v1) g();
    if (v1) g();
    if (b == 1 && !v1) g();",
    );
}

#[test]
fn a_variable_with_another_use_keeps_the_flags() {
    let stays = |body: &str| becomes(body, body);
    // Two conditions that say different things.
    stays(
        "
    flags_t v1 = __flags_x86_subtract_subtract32(a, 3);
    if (__x86_cond_l(v1)) g();
    if (__x86_cond_b(v1)) h();",
    );
    // Flags of another instruction, or from elsewhere.
    stays(
        "
    flags_t v1;
    v1 = __flags_x86_subtract_subtract32(a, 3);
    if (b == 0) v1 = __flags_x86_add_add32(a, 3);
    if (__x86_cond_b(v1)) h();",
    );
    stays(
        "
    flags_t v1 = b != 0 ? __flags_x86_subtract_subtract32(a, 3) : flags;
    if (__x86_cond_b(v1)) h();",
    );
    // Given within another value, or as a part of one.
    stays(
        "
    flags_t v1;
    g(v1 = __flags_x86_subtract_subtract32(a, 3));
    if (__x86_cond_b(v1)) h();",
    );
    stays(
        "
    flags_t v1 = __flags_x86_subtract_subtract32(a, 3) | b;
    if (__x86_cond_b(v1)) h();",
    );
    stays(
        "
    flags_t v1, v2;
    v2 = v1 = __flags_x86_subtract_subtract32(a, 3);
    if (__x86_cond_b(v1)) h(v2);",
    );
    // Read as flags.
    stays(
        "
    flags_t v1 = __flags_x86_subtract_subtract32(a, 3);
    if (__x86_cond_b(v1)) h(v1);",
    );
    // `jo` and `jp` have no comparison, and `jb` after `test` never jumps.
    stays(
        "
    flags_t v1 = __flags_x86_subtract_subtract32(a, 3);
    if (__x86_cond_p(v1)) h();",
    );
    stays(
        "
    flags_t v1 = __flags_x86_logic_and32(a, 3);
    if (__x86_cond_b(v1)) h();",
    );
    // Two variables of one name.
    stays(
        "
    if (a == 1) {
        flags_t v1 = __flags_x86_subtract_subtract32(a, 3);
        if (__x86_cond_b(v1)) h();
    } else {
        flags_t v1 = __flags_x86_subtract_subtract32(b, 3);
        if (__x86_cond_e(v1)) h();
    }",
    );
}

#[test]
fn the_sign_of_a_difference_is_not_the_sign_of_an_and() {
    let less = "__flags_x86_subtract_subtract32(a, b)";
    one(less, "s", "(int32_t)((uint32_t)a - (uint32_t)b) < 0");
    one(less, "ns", "(int32_t)((uint32_t)a - (uint32_t)b) >= 0");
    one(
        "__flags_x86_subtract_subtract8(a, a)",
        "s",
        "(int8_t)((uint8_t)a - (uint8_t)a) < 0",
    );
    // `5 - 0xfffffffb` alone has 32 bits, and is 10 there.
    one(
        "__flags_x86_subtract_subtract64(5, 0xfffffffb)",
        "s",
        "(int64_t)((uint64_t)5 - 0xfffffffb) < 0",
    );
}

#[test]
fn a_literal_without_a_sign_is_cast_where_the_sign_counts() {
    // `(int32_t)a < 7u` would compare without a sign.
    let seven = "__flags_x86_subtract_subtract32(a, 7u)";
    one(seven, "l", "(int32_t)a < (int32_t)7u");
    one(seven, "b", "(uint32_t)a < 7u");
}

#[test]
fn flags_read_inside_of_their_own_new_value_stay() {
    let body = "
    flags_t v1 = __flags_x86_subtract_subtract32(a, b);
    while (__x86_cond_b(v1)) {
        v1 = __flags_x86_subtract_subtract32(__x86_cond_b(v1) ? a : b, c);
    }";
    becomes(body, body);
}

const CODES: [&str; 16] = [
    "o", "no", "b", "ae", "e", "ne", "be", "a", "s", "ns", "p", "np", "l", "ge", "le", "g",
];

/// Whether the condition with the number `code` in the instruction holds for
/// `flags`, the processor's.
fn holds(code: usize, flags: u64) -> bool {
    let bit = |at: u32| flags >> at & 1 != 0;
    let (carry, parity, zero, sign, overflow) = (bit(0), bit(2), bit(6), bit(7), bit(11));
    let base = match code / 2 {
        0 => overflow,
        1 => carry,
        2 => zero,
        3 => carry || zero,
        4 => sign,
        5 => parity,
        6 => sign != overflow,
        _ => zero || sign != overflow,
    };
    base != (code % 2 == 1)
}

/// The flags the processor has after `name a, b` of `bits` bits.
#[cfg(target_arch = "x86_64")]
fn flags(name: &str, bits: u32, a: u64, b: u64) -> u64 {
    macro_rules! run {
        ($text:literal) => {{
            let out: u64;
            // SAFETY: the instruction works on two registers, and the stack is
            // as it was behind the `pop`.
            unsafe {
                std::arch::asm!($text, "pushfq", "pop {out}",
                    a = inout(reg_abcd) a => _, b = in(reg_abcd) b, out = lateout(reg) out);
            }
            out
        }};
    }
    match (name, bits) {
        ("cmp", 8) => run!("cmp {a:l}, {b:l}"),
        ("cmp", 16) => run!("cmp {a:x}, {b:x}"),
        ("cmp", 32) => run!("cmp {a:e}, {b:e}"),
        ("cmp", _) => run!("cmp {a:r}, {b:r}"),
        ("sub", 8) => run!("sub {a:l}, {b:l}"),
        ("sub", 16) => run!("sub {a:x}, {b:x}"),
        ("sub", 32) => run!("sub {a:e}, {b:e}"),
        ("sub", _) => run!("sub {a:r}, {b:r}"),
        ("test", 8) => run!("test {a:l}, {b:l}"),
        ("test", 16) => run!("test {a:x}, {b:x}"),
        ("test", 32) => run!("test {a:e}, {b:e}"),
        ("test", _) => run!("test {a:r}, {b:r}"),
        ("and", 8) => run!("and {a:l}, {b:l}"),
        ("and", 16) => run!("and {a:x}, {b:x}"),
        ("and", 32) => run!("and {a:e}, {b:e}"),
        (_, _) => run!("and {a:r}, {b:r}"),
    }
}

/// A value of C: the number, its bits and whether it has a sign.
type Number = (i128, u32, bool);

fn cast(value: i128, bits: u32, signed: bool) -> Number {
    let low = value & ((1 << bits) - 1);
    let below = signed && low >> (bits - 1) != 0;
    (if below { low - (1 << bits) } else { low }, bits, signed)
}

/// What C makes of the text of an expression with casts, `-`, `&`, comparisons
/// and the variables `names`.
struct Reader<'a> {
    rest: &'a str,
    names: &'a [(&'a str, Number)],
}

impl Reader<'_> {
    fn takes(&mut self, sign: &str) -> bool {
        let rest = self.rest.trim_start();
        let found = rest.strip_prefix(sign);
        self.rest = found.unwrap_or(rest);
        found.is_some()
    }

    /// The operators from the weakest: `&`, `==`, `<`, `-`.
    fn binary(&mut self, level: usize) -> Number {
        const LEVELS: [&[&str]; 4] = [
            &["& "],
            &["== ", "!= "],
            &["<= ", ">= ", "< ", "> "],
            &["- "],
        ];
        let Some(signs) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut left = self.binary(level + 1);
        while let Some(sign) = signs.iter().find(|sign| self.takes(sign)) {
            let right = self.binary(level + 1);
            // Both become `int` where that holds them, then the wider type.
            let int = |(value, bits, signed): Number| match bits < 32 {
                true => (value, 32, true),
                false => (value, bits, signed),
            };
            let (one, other) = (int(left), int(right));
            let bits = one.1.max(other.1);
            let signed = !(one.1 == bits && !one.2 || other.1 == bits && !other.2);
            let (a, b) = (cast(one.0, bits, signed).0, cast(other.0, bits, signed).0);
            let truth = |holds: bool| (i128::from(holds), 32, true);
            left = match sign.trim() {
                "&" => cast(a & b, bits, signed),
                "-" => {
                    let out = cast(a - b, bits, signed);
                    assert!(!signed || out.0 == a - b, "a signed difference overflows");
                    out
                }
                "==" => truth(a == b),
                "!=" => truth(a != b),
                "<" => truth(a < b),
                "<=" => truth(a <= b),
                ">" => truth(a > b),
                _ => truth(a >= b),
            };
        }
        left
    }

    fn unary(&mut self) -> Number {
        for bits in [8, 16, 32, 64] {
            for signed in [false, true] {
                if self.takes(&format!("({}int{bits}_t)", if signed { "" } else { "u" })) {
                    return cast(self.unary().0, bits, signed);
                }
            }
        }
        if self.takes("(") {
            let value = self.binary(0);
            assert!(self.takes(")"), "{}", self.rest);
            return value;
        }
        let rest = self.rest.trim_start();
        let end = rest
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        let (word, rest) = rest.split_at(end);
        self.rest = rest;
        if let Some((_, value)) = self.names.iter().find(|(name, _)| *name == word) {
            return *value;
        }
        let bare = word.strip_suffix('u').unwrap_or(word);
        let (value, hex) = match bare.strip_prefix("0x") {
            Some(digits) => (u64::from_str_radix(digits, 16).unwrap(), true),
            None => (bare.parse().unwrap(), false),
        };
        // The first type that holds it, of those its form allows.
        let (bits, signed) = [(32, true), (32, false), (64, true), (64, false)]
            .into_iter()
            .filter(|&(_, signed)| {
                if signed {
                    bare == word
                } else {
                    bare != word || hex
                }
            })
            .find(|&(bits, signed)| u128::from(value) >> (bits - u32::from(signed)) == 0)
            .unwrap();
        (i128::from(value), bits, signed)
    }
}

/// Every condition after every instruction that makes such flags, at every
/// width: the text that is printed says what the processor does. The operands
/// are variables of all types and literals.
#[cfg(target_arch = "x86_64")]
#[test]
fn every_printed_condition_is_the_one_the_processor_has() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for name in ["cmp", "sub", "test", "and"] {
        let subtracts = ["cmp", "sub"].contains(&name);
        let kind = match subtracts {
            true => "subtract_subtract",
            false => "logic_and",
        };
        for bits in [8_u32, 16, 32, 64] {
            for (code, text) in CODES.iter().enumerate() {
                // What has no comparison keeps the flags.
                let kept = matches!(*text, "o" | "no" | "p" | "np")
                    || !subtracts && matches!(*text, "b" | "ae");
                for round in 0..400 {
                    let edge = 1_u64 << (bits - 1);
                    let mut any = || match random() % 6 {
                        0 => random() % 4,
                        1 => edge.wrapping_add(random() % 4).wrapping_sub(2),
                        2 => (random() % 4).wrapping_neg(),
                        _ => random(),
                    };
                    let (a, b) = (any(), any());
                    let mask = u64::MAX >> (64 - bits);
                    // The upper bits of a wider variable are no part of it.
                    let (mut declared, mut operands, mut names) = (String::new(), vec![], vec![]);
                    for (index, value) in [a, b].into_iter().enumerate() {
                        let own = ["v2", "v3"][index];
                        let shape = random() % 12;
                        if shape < 2 {
                            let sign = ["", "u"][shape as usize];
                            operands.push((format!("{:#x}{sign}", value & mask), value & mask));
                        } else if shape == 2 && value >> 63 == 0 {
                            operands.push(((value & mask).to_string(), value & mask));
                        } else {
                            let wide = [bits, bits, 64][(random() % 3) as usize];
                            let signed = random() % 2 == 0;
                            let of = if signed { "" } else { "u" };
                            declared += &format!("    {of}int{wide}_t {own} = f();\n");
                            names.push((own, cast(i128::from(value), wide, signed)));
                            operands.push((own.to_owned(), value));
                        }
                    }
                    if round % 5 == 0 {
                        operands[1] = operands[0].clone();
                    }
                    let not = ["", "!"][(random() % 2) as usize];
                    let body = format!(
                        "void f(void) {{\n{declared}    flags_t v1 = __flags_x86_{kind}{bits}({}, {});\n    if ({not}__x86_cond_{text}(v1)) g();\n}}",
                        operands[0].0, operands[1].0
                    );
                    let mut lines: Vec<String> = body.lines().map(str::to_owned).collect();
                    apply(&mut lines);
                    let after = lines.join("\n");
                    assert_eq!(after == body, kept, "{body}\n{after}");
                    if kept {
                        continue;
                    }
                    let value = (lines.iter())
                        .find_map(|line| line.strip_prefix("    bool v1 = ")?.strip_suffix(';'))
                        .unwrap();
                    let mut reader = Reader {
                        rest: value,
                        names: &names,
                    };
                    let given = reader.binary(0).0 != 0;
                    assert_eq!(reader.rest, "", "{after}");
                    let read = match lines[lines.len() - 2].as_str() {
                        "    if (v1) g();" => given,
                        "    if (!v1) g();" => !given,
                        other => panic!("{other}"),
                    };
                    let flags = flags(name, bits, operands[0].1, operands[1].1);
                    assert_eq!(
                        read,
                        holds(code, flags) != (not == "!"),
                        "{name} {a:#x} {b:#x}\n{body}\n{after}"
                    );
                }
            }
        }
    }
}
