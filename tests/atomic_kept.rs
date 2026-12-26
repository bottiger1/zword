//! Atomic operations never leave the text, whatever stands beside them: on
//! `tests/fixtures/atomic_kept`, where each function's operations are known
//! from its source and the instruction the compiler made of them.

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

const IMAGES: [&str; 3] = [
    "atomic_kept/kept_O1.so",
    "atomic_kept/kept_O2.so",
    "atomic_kept/kept.dll",
];

/// The function's one operation and what stands before and after it. The
/// builtins are GNU C's and Microsoft's.
struct Case {
    name: &'static str,
    builtins: [&'static str; 2],
    /// Accesses that stay before and after the operation.
    before: usize,
    after: usize,
}

const fn case(
    name: &'static str,
    builtins: [&'static str; 2],
    before: usize,
    after: usize,
) -> Case {
    Case {
        name,
        builtins,
        before,
        after,
    }
}

const ADD: [&str; 2] = ["__atomic_fetch_add(", "_InterlockedExchangeAdd("];
/// GCC subtracts a constant; Microsoft has one intrinsic for both.
const SUB: [&str; 2] = ["__atomic_fetch_sub(", "_InterlockedExchangeAdd("];
const OR: [&str; 2] = ["__atomic_fetch_or(", "_InterlockedOr("];
const AND: [&str; 2] = ["__atomic_fetch_and(", "_InterlockedAnd("];
const SWAP: [&str; 2] = ["__atomic_exchange_n(", "_InterlockedExchange("];
/// An exchange whose old value nothing reads.
const PUT: [&str; 2] = ["__atomic_store_n(", "_InterlockedExchange("];
const CAS: [&str; 2] = [
    "__sync_val_compare_and_swap(",
    "_InterlockedCompareExchange(",
];

/// The lines of the function's body.
fn code(answer: &serde_json::Value) -> String {
    let text = exports::body(answer);
    let start = text.find(") {\n").expect("a function");
    text[start..].to_owned()
}

/// A line that stores to memory: `*p = `, `p[1] = `, `p->field_4 = `,
/// `obj_14.f_0 = `.
fn stores(line: &str) -> usize {
    let line = line.trim();
    if line.contains("__") && line.contains("&") || line.contains("_Interlocked") {
        return 0;
    }
    line.rsplit(" = ")
        .skip(1)
        .filter(|left| {
            left.starts_with('*')
                || left.ends_with(']')
                || left.contains("->field_")
                || left.contains(".f_")
        })
        .count()
}

/// The variables the text reads and never sets.
fn never_set(text: &str) -> Vec<String> {
    let mut read = Vec::new();
    let mut set = Vec::new();
    for line in text.lines().filter(|line| line.starts_with(' ')) {
        let words: Vec<&str> = line
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|word| {
                word.strip_prefix('v').is_some_and(|rest| {
                    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
                })
            })
            .collect();
        for word in words {
            let target = format!("{word} = ");
            if line.contains(&target) {
                set.push(word.to_owned());
            }
            // A declaration alone reads nothing.
            if line.contains('=') || line.contains('(') || line.contains("return") {
                read.push(word.to_owned());
            }
        }
    }
    read.retain(|word| !set.contains(word));
    read
}

#[test]
fn an_atomic_operation_stays_whatever_stands_beside_it() {
    let store = fixtures::Scratch::new("atomic_kept");
    for case in [
        case("over_add", ADD, 0, 1),
        case("over_cas", CAS, 0, 1),
        case("over_swap", SWAP, 0, 1),
        case("over_unread", AND, 0, 1),
        case("over_wide", CAS, 0, 1),
        case("frame_add", ADD, 1, 1),
        case("frame_swap", SWAP, 1, 1),
        case("frame_end", OR, 1, 1),
        case("around", ADD, 1, 1),
        case("wake", SWAP, 0, 0),
        case("take", SWAP, 0, 0),
        case("drop", SUB, 0, 0),
        case("split_add", ADD, 0, 0),
        case("split_sub", ADD, 0, 0),
        case("low_byte", AND, 0, 0),
        case("high_half", AND, 0, 0),
        case("set_high", OR, 0, 0),
        case("cas_zero", CAS, 0, 0),
        case("cas_bool", CAS, 0, 0),
    ] {
        for image in IMAGES {
            for view in [&[][..], &["--readable"]] {
                let answer = exports::decompile(&store.0, image, case.name, view);
                let text = code(&answer);
                let place = format!("{image} {} {view:?}", case.name);
                let builtin = case.builtins[usize::from(image.ends_with(".dll"))];
                assert_eq!(text.matches(builtin).count(), 1, "{place}:\n{text}");
                assert_eq!(answer["status"], "complete", "{place}:\n{text}");
                assert_eq!(never_set(&text), [""; 0], "{place}:\n{text}");
                let at = text.find(builtin).unwrap();
                let count = |part: &str| part.lines().map(stores).sum::<usize>();
                assert_eq!(count(&text[..at]), case.before, "{place}, before:\n{text}");
                assert_eq!(count(&text[at..]), case.after, "{place}, after:\n{text}");
            }
        }
    }
}

/// A run of stores of one value prints as one assignment; an exchange among
/// them is not one of them.
#[test]
fn an_exchange_is_no_part_of_a_chained_assignment() {
    let store = fixtures::Scratch::new("atomic_kept_chain");
    for name in ["zeros", "same", "over_store"] {
        for image in IMAGES {
            for view in [&[][..], &["--readable"]] {
                let answer = exports::decompile(&store.0, image, name, view);
                let text = code(&answer);
                // `zeros` is `void`; GCC's EAX then holds the old value,
                // which the text may show as the result.
                let count = [PUT[0], SWAP[0], SWAP[1]]
                    .iter()
                    .map(|builtin| text.matches(builtin).count())
                    .sum::<usize>();
                assert_eq!(count, 1, "{image} {name}:\n{text}");
                let plain = text.lines().map(stores).sum::<usize>();
                let expected = if name == "over_store" { 1 } else { 2 };
                assert_eq!(plain, expected, "{image} {name}:\n{text}");
            }
        }
    }
}

/// A store before a fence is seen before it.
#[test]
fn a_fence_keeps_the_store_before_it() {
    let store = fixtures::Scratch::new("atomic_kept_fence");
    for image in IMAGES {
        let answer = exports::decompile(&store.0, image, "around_fence", &[]);
        let text = code(&answer);
        let fence = ["__atomic_thread_fence(", "__faststorefence("]
            .iter()
            .find_map(|fence| text.find(fence))
            .unwrap_or_else(|| panic!("{image}:\n{text}"));
        let (before, after) = text.split_at(fence);
        assert!(
            before.contains(" = 1;") && after.contains(" = 2;"),
            "{image}:\n{text}"
        );
    }
}

/// `x = x` of a volatile whose address `start` was given: GCC writes no
/// slot back that the source does not ask for.
#[test]
fn a_volatile_object_written_back_shows_the_store() {
    let store = fixtures::Scratch::new("atomic_kept_volatile");
    for image in &IMAGES[..2] {
        let answer = exports::decompile(&store.0, image, "again", &[]);
        let text = code(&answer);
        let start = text.find("start(").expect("the first call");
        let stop = text.find("stop(").expect("the second call");
        assert_eq!(
            text[start..stop].lines().map(stores).sum::<usize>(),
            1,
            "{image}:\n{text}"
        );
    }
}

/// How often the text reads memory: `*p`, `p[1]`, `p->field_4`, not what a
/// line stores to nor an address (`&p->field_0`).
fn memory_reads(text: &str) -> usize {
    let mut reads = 0;
    for line in text.lines() {
        let line = line.split("//").next().unwrap();
        let value = match line.rsplit_once(" = ") {
            Some((_, value)) if stores(line) > 0 => value,
            _ => line,
        };
        let mut rest = value;
        while let Some(at) = rest.find(['&', '*', '[', '-']) {
            let (mark, behind) = (rest.as_bytes()[at], &rest[at + 1..]);
            rest = behind;
            match mark {
                b'&' => {
                    rest = behind.trim_start_matches(|c: char| {
                        c.is_ascii_alphanumeric() || "_*->[].".contains(c)
                    });
                }
                b'*' if behind.starts_with(|c: char| c.is_ascii_alphabetic() || c == '(') => {
                    reads += 1;
                }
                b'[' => reads += 1,
                b'-' if behind.starts_with(">field_") => reads += 1,
                _ => {}
            }
        }
    }
    reads
}

#[test]
fn the_reads_of_a_line_are_counted() {
    for (line, reads) in [
        ("    uint32_t v1 = *rdi;", 1),
        ("    uint32_t v1 = *(uint32_t*)rsi;", 1),
        ("    rdi->field_4 = v5;", 0),
        ("    rdi->field_4 = rdi->field_0;", 1),
        (
            "    v2 = __atomic_fetch_add(&*rdi, v1, __ATOMIC_SEQ_CST);",
            0,
        ),
        (
            "    v2 = __atomic_fetch_add(&rdi->field_0, rdi->field_0, 5);",
            1,
        ),
        (
            "    v2 = _InterlockedExchange((long volatile *)&*rcx, v1);",
            0,
        ),
        ("    return v1 * 3 + rdi[1] - v2;", 1),
    ] {
        assert_eq!(memory_reads(line), reads, "{line}");
    }
}

/// The machine code reads the memory once in front of the operation, which
/// may change it, also through the other pointer: the text reads it there
/// and never behind. Where the code reads again, so does the text: the
/// source asks for it, or GCC loads a plain object twice. `behind`: such
/// loads of the GCC and the MSVC images.
#[test]
fn a_load_in_front_of_an_atomic_operation_is_not_repeated_behind_it() {
    let store = fixtures::Scratch::new("atomic_reread");
    for (name, builtins, behind) in [
        ("sum_stored", ADD, [0, 0]),
        ("sum_decides", ADD, [0, 0]),
        ("sum_returned", ADD, [0, 0]),
        ("swap_next", SWAP, [0, 0]),
        ("cas_seen", CAS, [0, 0]),
        ("inc_beside", ADD, [0, 0]),
        ("other_sum", ADD, [0, 0]),
        ("other_beside", SWAP, [0, 0]),
        ("other_plain", ADD, [1, 0]),
        ("read_again", ADD, [1, 1]),
        ("other_again", ADD, [1, 1]),
    ] {
        for image in [
            "reread_O1.so",
            "reread_O2.so",
            "reread_O1.dll",
            "reread_O2.dll",
        ] {
            for view in [&[][..], &["--readable"]] {
                let path = format!("atomic_kept/{image}");
                let answer = exports::decompile(&store.0, &path, name, view);
                let text = code(&answer);
                let place = format!("{image} {name} {view:?}:\n{text}");
                let microsoft = usize::from(image.ends_with(".dll"));
                let builtin = builtins[microsoft];
                let (before, after) = text.split_once(builtin).expect(&place);
                assert!(!after.contains(builtin), "{place}");
                assert_eq!(answer["status"], "complete", "{place}");
                let (arguments, after) = after.split_once(';').expect(&place);
                // The readable view may give the one load as an argument, which
                // is read in front of the operation too.
                let given = memory_reads(arguments);
                assert_eq!(memory_reads(before) + given, 1, "in front, {place}");
                assert!(given == 0 || !view.is_empty(), "arguments, {place}");
                assert_eq!(memory_reads(after), behind[microsoft], "behind, {place}");
            }
        }
    }
}

/// Each operation of `tests/fixtures/atomic_steps` is one locked instruction
/// in both images, wherever its object lies, so the text holds its builtin
/// once and names the object nowhere else: an old value, a new value and a
/// test of either come from the builtin's result. The source reads the
/// object a second time in `again` alone.
#[test]
fn an_atomic_operation_is_one_step_wherever_its_object_lies() {
    const ADD2: [&str; 2] = ["__atomic_fetch_add(", "_InterlockedExchangeAdd16("];
    const SUB2: [&str; 2] = ["__atomic_fetch_sub(", "_InterlockedExchangeAdd16("];
    const AND2: [&str; 2] = ["__atomic_fetch_and(", "_InterlockedAnd16("];
    const OR1: [&str; 2] = ["__atomic_fetch_or(", "_InterlockedOr8("];
    const ADD8: [&str; 2] = ["__atomic_fetch_add(", "_InterlockedExchangeAdd64("];
    const SUB8: [&str; 2] = ["__atomic_fetch_sub(", "_InterlockedExchangeAdd64("];
    const XOR: [&str; 2] = ["__atomic_fetch_xor(", "_InterlockedXor("];
    let store = fixtures::Scratch::new("atomic_steps");
    // The operation, whether its result is used, and the reads of the object
    // that follow it.
    for (name, builtins, used, reads) in [
        ("inc", ADD, false, 0),
        ("dec", SUB, false, 0),
        ("add", ADD, false, 0),
        ("add_five", ADD, false, 0),
        ("sub", ADD, false, 0),
        ("and", AND, false, 0),
        ("or", OR, false, 0),
        ("xor", XOR, false, 0),
        ("not", XOR, false, 0),
        ("swap", PUT, false, 0),
        ("from", SWAP, false, 0),
        ("cas", CAS, false, 0),
        ("inc2", ADD2, false, 0),
        ("dec2", SUB2, false, 0),
        ("and2", AND2, false, 0),
        ("or1", OR1, false, 0),
        ("inc8", ADD8, false, 0),
        ("dec8", SUB8, false, 0),
        ("add8", ADD8, false, 0),
        ("again", ADD, false, 1),
        ("old_add", ADD, true, 0),
        ("old_inc", ADD, true, 0),
        ("old_swap", SWAP, true, 0),
        ("old_cas", CAS, true, 0),
        ("new_inc", ADD, true, 0),
        ("new_dec", ADD, true, 0),
        ("new_add", ADD, true, 0),
        ("new_inc8", ADD8, true, 0),
        ("last", SUB, true, 0),
        ("first", ADD, true, 0),
        ("below", SUB, true, 0),
    ] {
        for place in ["fixed", "indexed", "through"] {
            for image in ["atomic_steps/steps.so", "atomic_steps/steps.dll"] {
                let function = format!("{place}_{name}");
                let answer = exports::decompile(&store.0, image, &function, &[]);
                let text = code(&answer);
                let case = format!("{image} {function}:\n{text}");
                let builtin = builtins[usize::from(image.ends_with(".dll"))];
                assert_eq!(text.matches(builtin).count(), 1, "{case}");
                let (before, rest) = text.split_once(builtin).unwrap();
                let (line, after) = rest.split_once('\n').unwrap();
                let object = line.split_once('&').expect("an address").1;
                let object = object.split_once(", ").unwrap().0;
                // `uint32_t *v1 = ` declares the pointer to it.
                let declared = format!("_t {object} = ");
                let count = |part: &str| {
                    part.replace(&declared, "")
                        .lines()
                        .filter(|line| !line.trim_start().starts_with("extern "))
                        .map(|line| line.matches(object).count())
                        .sum::<usize>()
                };
                assert_eq!(count(before), 0, "{case}");
                assert_eq!(count(line), 1, "{case}");
                assert_eq!(count(after), reads, "{case}");
                if used {
                    let old = before.lines().last().unwrap().trim();
                    let old = old.strip_suffix(" =").expect(&case);
                    let old = old.rsplit(' ').next().unwrap();
                    assert!(after.contains(old), "{case}");
                }
                assert_eq!(never_set(&text), [""; 0], "{case}");
            }
        }
    }
}

/// `return ADD(&count, n) + n;` of an object of the frame that a call was
/// given: another thread may have changed it since.
#[test]
fn an_object_of_the_frame_is_updated_in_one_step() {
    let store = fixtures::Scratch::new("atomic_steps_local");
    for (image, builtin) in [
        ("atomic_steps/steps.so", ADD[0]),
        ("atomic_steps/steps.dll", ADD[1]),
    ] {
        let answer = exports::decompile(&store.0, image, "local_new", &[]);
        let text = code(&answer);
        assert_eq!(text.matches(builtin).count(), 2, "{image}:\n{text}");
        let last = text.lines().rfind(|line| line.contains(builtin)).unwrap();
        let old = last.trim().split_once(" = ").expect("a kept result").0;
        let old = old.rsplit(' ').next().unwrap();
        assert!(text.contains(&format!("{old} + ")), "{image}:\n{text}");
    }
}
