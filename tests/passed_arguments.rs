//! What the text passes at a call, on `tests/fixtures/passed_arguments`,
//! `tests/fixtures/kept_registers` and `tests/fixtures/low_words`: C++ built
//! by MSVC and g++, its source beside it. The expected lists are the source's calls, and what
//! `objdump -d` shows in the registers before each.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    image: PathBuf,
    store: PathBuf,
}

impl Fixture {
    fn of(directory: &str, file: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            image: Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(directory)
                .join(file),
            // The store refuses redirected roots.
            store: std::env::temp_dir().canonicalize().unwrap().join(format!(
                "zword-passed-arguments-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )),
        }
    }

    /// The readable text of `function` with the types of the image's PDB.
    fn typed_text(&self, function: &str) -> String {
        self.typed(function, &["--readable"])
    }

    /// The text of `function` under `flags`, with the types of the image's PDB.
    fn typed(&self, function: &str, flags: &[&str]) -> String {
        let run = |arguments: &[&std::ffi::OsStr]| {
            let output = Command::new(env!("CARGO_BIN_EXE_zword"))
                .env("ZWORD_SYMBOL_PATH", "")
                .args(arguments)
                .arg("--store")
                .arg(&self.store)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{function}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap()
        };
        let (image, pdb) = (self.image.as_os_str(), self.image.with_extension("pdb"));
        run(&["types-load".as_ref(), image, pdb.as_os_str()]);
        let mut arguments = vec!["decompile".as_ref(), image, function.as_ref()];
        arguments.push("--text".as_ref());
        arguments.extend(flags.iter().map(std::ffi::OsStr::new));
        run(&arguments)
    }

    fn text(&self, function: &str, flags: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_zword"))
            .env("ZWORD_SYMBOL_PATH", "")
            .arg("decompile")
            .arg(&self.image)
            .args([function, "--text", "--no-pdb", "--store"])
            .arg(&self.store)
            .args(flags)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{function}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// The default text of `function` has each of `default`, its readable
    /// text each of `readable`.
    fn check(&self, function: &str, default: &[&str], readable: &[&str]) {
        for (flags, wanted) in [(&[][..], default), (&["--readable"][..], readable)] {
            let text = self.text(function, flags);
            for part in wanted {
                assert!(text.contains(part), "{function} {flags:?} {part}: {text}");
            }
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store);
    }
}

/// The readable headers of `low.cpp`. A parameter of 32 bits is declared so
/// where the code adds whole registers and keeps 32 bits of the sum, and where
/// the register goes on to a function that does so. One of 64 bits stays,
/// whatever its low half is used for beside: a bit above it is returned,
/// compared, stored, subtracted, shifted down, or read by a callee, a callee of that, a
/// recursive one or one called through a pointer.
#[test]
fn a_parameter_whose_low_32_bits_matter_is_declared_so() {
    // By parameter: `w` a word of 32 bits, `q` all 64, `p` a pointer, `?` a
    // word of the source the code does not show to be one, `d` a pointer of
    // which g++ subtracts all 64 bits and cl only 32, `s` a shorter word,
    // which System V callers extend.
    let functions = [
        ("scaled", "ww"),
        ("turned", "ww"),
        ("shifted", "ww"),
        ("scaled_whole", "qq"),
        ("shifted_whole", "qq"),
        ("halves", "qw"),
        ("also_compared", "qq"),
        ("also_stored", "qwp"),
        ("packed", "w?"),
        ("distance", "ddp"),
        ("hands_words", "ww"),
        ("hands_through", "ww"),
        ("only_hands", "ww"),
        ("hands_joined", "ww"),
        ("hands_whole", "qq"),
        ("hands_deeper", "qq"),
        ("hands_again", "qw"),
        ("hands_outside", "q?"),
        ("hands_pair", "wwq"),
        ("hands_byte", "s?"),
        ("hands_chosen", "sw"),
        ("hands_looped", "s?"),
    ];
    for file in ["low_o1.dll", "low_o2.dll", "low_o1.so", "low_o2.so"] {
        let fixture = Fixture::of("low_words", file);
        for (function, parameters) in functions {
            let text = fixture.text(function, &["--readable"]);
            let header = text
                .lines()
                .find(|line| line.contains(&format!(" {function}(")) && line.ends_with('{'))
                .unwrap_or_else(|| panic!("{file} {function}: {text}"));
            let list = &header[header.find('(').unwrap() + 1..header.rfind(')').unwrap()];
            let types: Vec<(&str, &str)> = list
                .split(", ")
                .map(|parameter| parameter.rsplit_once(' ').unwrap())
                .collect();
            assert_eq!(types.len(), parameters.len(), "{file} {function}: {text}");
            for ((ty, name), kind) in types.iter().zip(parameters.chars()) {
                let right = match kind {
                    'w' => matches!(*ty, "uint32_t" | "int32_t"),
                    'q' => *ty == "uint64_t",
                    'd' => file.ends_with("dll") || *ty == "uint64_t",
                    's' => file.ends_with("so") || *ty != "uint32_t",
                    'p' => name.starts_with('*') || *ty == "uint64_t",
                    _ => true,
                };
                assert!(right, "{file} {function} {parameters}: {text}");
            }
        }
    }
}

/// A number a function only hands on, in another register than it got it in
/// (`hands_on(a, x)` calls `above(a + 1, 8.0, x)`), is its parameter: the
/// call of it passes the caller's own number, and where the text cannot
/// say what the register holds the function is not complete. What MSVC keeps
/// in R9 over the call, to add it afterwards, is only a possible argument.
#[test]
fn a_number_a_callee_hands_on_is_an_argument() {
    for (file, argument) in [
        // RSI holds what the caller left; the callee does not read it.
        ("passed_gcc.so", "hands_on(rdi, /*xmm0*/ xmm0)"),
        ("passed.dll", "/*xmm1*/ xmm1 /* r8, r9=rcx? */) "),
        ("passed_o1.dll", "/*xmm1*/ xmm1 /* r8, r9=rcx? */) "),
    ] {
        let fixture = Fixture::of("passed_arguments", file);
        fixture.check("read_and_passed", &[argument], &[argument]);
        for flags in [&[][..], &["--readable"][..]] {
            let text = fixture.text("set_and_passed", flags);
            assert!(
                text.contains("// partial: ") || text.contains("/*double*/"),
                "{file}: {text}"
            );
        }
    }
}

/// `three(2.5, d, 2.5)`: MSVC sets the third register and copies it to the
/// first. What the callee does behind a switch the analysis does not
/// resolve, nobody knows: the copied value is shown.
#[test]
fn a_copied_number_is_shown_to_a_callee_not_followed() {
    let msvc = Fixture::of("passed_arguments", "passed.dll");
    let text = msvc.text("same_first_and_third", &[]);
    let call = text
        .lines()
        .find(|line| line.contains("return sub_"))
        .unwrap_or_else(|| panic!("{text}"));
    assert_eq!(call.matches("/*double*/ 2.5 ").count(), 2, "{text}");
}

/// A constant printed where the code has its variable is computed with at
/// the variable's width: `280 + b` and `0xfffffff0 * 2` at 64 bits.
#[test]
fn a_constant_keeps_the_width_of_its_variable() {
    for (file, sum) in [
        ("passed_gcc.so", "return (uint64_t)rsi + 0x118;"),
        ("passed.dll", "return (uint64_t)rdx + 0x118;"),
        ("passed_o1.dll", "return (uint64_t)rdx + 0x118;"),
    ] {
        Fixture::of("passed_arguments", file).check("plus_wide", &[sum], &[sum]);
    }
    Fixture::of("passed_arguments", "passed_o1.dll").check(
        "doubled",
        &[
            "(uint64_t)0xfffffff0 * 2 - 2;",
            "(uint64_t)0xfffffff7 * 2 - 2;",
        ],
        &[
            "(uint64_t)0xfffffff0 * 2 - 2;",
            "(uint64_t)0xfffffff7 * 2 - 2;",
        ],
    );
}

/// The store of the C++ exception state (-2) at the bottom of the frame is
/// no fifth argument. A fifth argument stays, a -2 as well where the
/// function has no exception state.
#[test]
fn the_exception_state_is_no_argument() {
    for file in ["passed.dll", "passed_o1.dll"] {
        let fixture = Fixture::of("passed_arguments", file);
        for flags in [&[][..], &["--readable"][..]] {
            let text = fixture.text("four_in_a_guard", flags);
            assert!(text.contains(", 2, 3, 4)"), "{file}: {text}");
            let passed = "0xfffffffffffffffe)";
            assert!(!text.contains(passed), "{file}: {text}");
            let text = fixture.text("five_in_a_guard", flags);
            assert!(text.contains(", 2, 3, 4, "), "{file}: {text}");
            assert!(text.contains(" 5)"), "{file}: {text}");
            let text = fixture.text("minus_two", flags);
            assert!(text.contains(", 2, 3, 4, "), "{file}: {text}");
            assert!(text.contains("0xfffffffffffffffe)"), "{file}: {text}");
        }
    }
}

/// `notes(a, b, 7); f(a, b)`: R8 still holds the 7 the first call was
/// given, which `notes` leaves alone. Nothing shows `f` to take it.
#[test]
fn a_value_carried_over_a_call_is_a_doubtful_argument() {
    let text = Fixture::of("passed_arguments", "passed.dll").text("carried", &[]);
    assert!(text.contains("(rdx, r8, 7, "), "{text}");
    assert!(text.contains("(rdx /* rdx=r8, r8=7, r9=rdx? */)"), "{text}");
    // The pointer called stays in RDI over `notes`: it is not its result.
    let gcc = Fixture::of("passed_arguments", "passed_gcc.so");
    gcc.check(
        "carried",
        &["return (*rdi)(rsi /* rsi=rdx? */)"],
        &["(*rdi)(rsi"],
    );
}

/// Values the compiler keeps in argument registers over a call it knows to
/// leave them alone are the arguments of the next one:
/// `quiet(); five(1, 2, 3, d, state[1]);` and
/// `seven(...); quiet_too(); five(state[1], 3, 4, d, p);`.
#[test]
fn a_value_kept_over_a_call_is_an_argument() {
    let msvc = Fixture::of("kept_registers", "kept.dll");
    let gcc = Fixture::of("kept_registers", "kept_gcc.so");
    for (fixture, plain, stays, five) in [
        (
            &msvc,
            "v1 = g_180003018;\n    return /*?*/ sub_1800010e0(1, 2, 3, /*?*/ r9, v1)",
            "(g_180003018, 3, 4, /*?*/ r9, rcx",
            "sub_1800010e0(1, 2, 3, /*?*/ r9, 5",
        ),
        (
            &gcc,
            "five(1, 2, 3, rcx, *(uint64_t*)((uint64_t)&state + 0x8)",
            ", 3, 4, rcx, rdi)",
            "five(1, 2, 3, rcx, 5)",
        ),
    ] {
        fixture.check("fourth_stays_plainly", &[plain], &[]);
        fixture.check("fourth_stays", &[stays], &[]);
        fixture.check("five_after_five", &[five], &[]);
    }
}

/// A callee that reads a stack parameter only as the memory operand of a
/// comparison or an addition (`comisd xmm0, [rsp + 0x30]`) takes it, and
/// under Microsoft x64 the four register positions before it. Where the
/// text cannot show it the function is partial.
#[test]
fn a_number_read_in_memory_is_an_argument() {
    let msvc = Fixture::of("passed_arguments", "stacked.dll");
    // `sixth(a + 1, b, c, d, 2.0, e) + a`; `e` is at [rsp + 0x28] on entry.
    let shown = "(uint32_t)(v2 + 1), rdx, /*?*/ r8, /*?*/ r9, /*?*/ __double_bits(2.0";
    // The readable text needs no copy of it.
    let sixth = [shown, "v1 = stack_28;", ", v1)"];
    msvc.check("passes_sixth", &sixth, &[shown, ", stack_28) + v2;"]);
    // The 2.0 and the 31.0, which one 16-byte load reads: their bits.
    let text = msvc.text("passes_constants", &[]);
    let list = text
        .split_once("(uint32_t)(v1 + 1), rdx, /*?*/ r8, /*?*/ r9, /*?*/ ")
        .and_then(|(_, rest)| rest.split_once(')'))
        .unwrap_or_else(|| panic!("{text}"))
        .0;
    let bits = [2.0f64, 31.0].map(|number| format!("{:#x} /*", number.to_bits()));
    assert!(
        list.starts_with(&bits[0]) && list.contains(&format!(", {}", bits[1])),
        "{text}"
    );
    // System V: the ninth number, `movsd [rsp], xmm1` before the call.
    let gcc = Fixture::of("passed_arguments", "stacked_gcc.so").text("passes_ninth", &[]);
    assert!(
        gcc.contains("// partial: stack argument of a call is not rendered (at 0x10d5)"),
        "{gcc}"
    );
}

/// A table above the argument slots indexed by a number that may be negative,
/// as far as the code says: the callee reads the five slots, and the last
/// store in each is its argument. Where a store through the index stands
/// between, only the slot stored after it is known.
#[test]
fn stack_arguments_below_an_indexed_table_are_shown() {
    let msvc = Fixture::of("passed_arguments", "stacked.dll");
    let first = ", 0x20, /*low 32*/ 0x202400b, ";
    let all = "r8, /*float*/ 100.0f /* 0x180002140 */, /*low 32*/ 7, ";
    let known = format!("{first}{all}");
    // The readable text leaves out where the number was read.
    let plain = known.replace(" /* 0x180002140 */", "");
    msvc.check("passes_beside_table", &[&known], &[&plain]);
    for view in [&[][..], &["--readable"]] {
        // The table is written between the function's entry and the call: a
        // sixth slot, which the callee ignores, is not ruled out.
        let text = msvc.text("passes_beside_table", view);
        assert!(text.contains("// partial: stack argument"), "{text}");
        assert!(text.contains(", ?)"), "{text}");
        let text = msvc.text("passes_after_a_store", view);
        assert!(text.contains(&format!("{first}?)")), "{text}");
        assert!(text.contains("// partial: stack argument"), "{text}");
    }
}

/// The declaration of a library function says which registers it takes, in
/// which order, whatever else they and the others hold: the number a
/// comparison read before, the function's own parameters, an integer
/// declared after a number.
#[test]
fn a_library_function_takes_what_its_declaration_says() {
    let calls: [(&str, &str, &[&str]); 4] = [
        (
            "numbers_gcc.so",
            "below_root",
            &["v2 = rsi[1];", "sqrtf(/*float*/ v2)"],
        ),
        (
            "numbers_o0.so",
            "scaled",
            &["ldexpf(/*float*/ _mm_cvtss_f32((__m128)xmm0), (uint64_t)rdi)"],
        ),
        (
            "numbers.dll",
            "below_root",
            &["v1 = rdx[1];", "sqrtf(/*float*/ v1)"],
        ),
        (
            "numbers_od.dll",
            "below_root",
            &["sqrtf(/*float*/ *(float*)(rdx + 4))"],
        ),
    ];
    for (file, function, wanted) in calls {
        Fixture::of("passed_arguments", file).check(function, wanted, wanted);
    }
    for (file, function, wanted) in [
        ("numbers_gcc.so", "scaled", "ldexpf(/*xmm0*/ xmm0, rdi)"),
        (
            "numbers_gcc.so",
            "turn",
            "atan2(/*xmm0*/ xmm0, /*xmm1*/ xmm1)",
        ),
        // `ldexpf` is inline there: `(float)ldexp((double)a, n)`.
        (
            "numbers.dll",
            "scaled",
            "ldexp(/*double*/ (double)xmm0, rdx)",
        ),
        ("numbers.dll", "turn", "atan2(/*xmm0*/ xmm0, /*xmm1*/ xmm1)"),
        (
            "numbers.dll",
            "swapped",
            "fmod(/*xmm0*/ xmm1, /*xmm1*/ xmm0)",
        ),
        (
            "numbers_o0.so",
            "swapped",
            "fmod(/*double*/ local_18, /*double*/ local_10)",
        ),
    ] {
        let fixture = Fixture::of("passed_arguments", file);
        fixture.check(function, &[wanted], &[wanted]);
        for flags in [&[][..], &["--readable"][..]] {
            let text = fixture.text(function, flags);
            assert!(!text.contains("// partial: "), "{file} {function}: {text}");
            assert!(
                !text.contains("arguments inferred"),
                "{file} {function}: {text}"
            );
        }
    }
}

/// `doubled(fabsf(s->base), n)`: GCC -O0 loads `n` into EDX, copies it to
/// EDI, and leaves RSI as it came. Neither is shown to be an argument, and
/// the number passed beside them does not make them one.
#[test]
fn a_number_does_not_vouch_for_the_integers_before_it() {
    let list = ["doubled(v1, /*float*/ ", " /* rsi, rdx=v1? */)"];
    Fixture::of("passed_arguments", "numbers_o0.so").check("doubled_size", &list, &list);
    // The MSVC callee's own code settles both positions.
    let settled = "(/*xmm0*/ v1, rdx)";
    Fixture::of("passed_arguments", "numbers_od.dll").check("doubled_size", &[settled], &[settled]);
}

/// `unknown(sum)` after `s->scale = sum * 2`: GCC keeps `sum` in XMM0, where
/// the addition read it. Nothing is known of the callee, so what the
/// function wrote into the XMM registers may be its arguments; none of them
/// is known to be one. At -O0 the call goes through RDX, which holds the
/// function's address.
#[test]
fn a_number_read_before_a_call_through_a_pointer_may_be_its_argument() {
    let list = "(? /* xmm0=v1, xmm1=v2? */)";
    Fixture::of("passed_arguments", "numbers_gcc.so").check("asked", &[list], &[list]);
    let list = "(*v3)(rdi, /*float*/ v2 /* rsi, rdx=v3, xmm1=v1? */)";
    Fixture::of("passed_arguments", "numbers_o0.so").check("asked", &[list], &[list]);
}

/// `halved(root + 2.0f)`: the pointers GCC reloaded for the stores before it
/// are still in RDI and RSI, and the callee's code uses neither.
#[test]
fn pointers_beside_a_number_are_marked_where_the_callee_ignores_them() {
    let list = "halved(/*?*/ v4, /*float*/ v5 /* rsi=v3? */)";
    Fixture::of("passed_arguments", "numbers_gcc.so").check("kept_beside", &[list], &[]);
    let readable =
        Fixture::of("passed_arguments", "numbers_gcc.so").text("kept_beside", &["--readable"]);
    assert!(!readable.contains("halved(v4"), "{readable}");
}

/// Behind an argument read from a table with an index that may be negative
/// stands one more: the source passes 7, 6, 6 and 7. A callee may read a
/// number on the stack by `cvttss2si` alone, and may leave a parameter unread:
/// a slot written for the call and not shown is a `?`, never left out.
#[test]
fn an_argument_behind_an_indexed_table_is_shown_or_in_doubt() {
    for image in ["behind_o1.dll", "behind_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", image);
        for view in [&[][..], &["--readable"]] {
            for (function, passed) in [
                ("passes_two_floats", 7),
                ("passes_a_float", 6),
                ("passes_a_double", 6),
                ("passes_structures", 7),
            ] {
                let text = fixture.text(function, view);
                // Its only call; the header names the function itself.
                let callee = text[text.find(") {\n").unwrap()..]
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .find(|word| word.starts_with("sub_"))
                    .unwrap();
                let list = &lists(&text, callee)[0];
                assert!(list.len() >= passed, "{function}: {text}");
                assert!(!list[..passed].iter().any(|one| one == "?"), "{text}");
            }
            let text = fixture.text("passes_an_unread_one", view);
            let list = &lists(&text, "unread_last")[0];
            assert!(list.len() == 6 && list[5] == "?", "{text}");
            assert!(text.contains("// partial: stack argument"), "{text}");
        }
    }
}

/// `relay` and `relay_flag` read the low 32 and 8 bits of the slots the
/// caller wrote as much of (`mov dword [rsp+20h]`, `mov byte [rsp+28h]`), and
/// jump through a virtual function that is not known with the slots in
/// place: the values are shown, and whether more is read stays open. `add`
/// returns, and a slot written whole has no more to read.
#[test]
fn a_part_of_a_slot_a_tail_jump_hands_on_is_shown_and_in_doubt() {
    for image in ["handed_o1.dll", "handed_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", image);
        for (function, low, open) in [
            ("passes_a_number", &["32"][..], true),
            ("passes_a_flag", &["32", "8"], true),
            ("passes_a_wide", &[], false),
            ("passes_to_a_return", &["32", "8"], false),
        ] {
            for view in [&[][..], &["--readable"]] {
                let text = fixture.text(function, view);
                let callee = text[text.find(") {\n").unwrap()..]
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .find(|word| word.starts_with("sub_"))
                    .unwrap();
                let list = &lists(&text, callee)[0];
                for (position, bits) in low.iter().enumerate() {
                    let note = format!("/*low {bits}*/ ");
                    assert!(list[4 + position].starts_with(&note), "{text}");
                }
                assert_eq!(list.last().unwrap().starts_with('?'), open, "{text}");
                let passed = 4 + low.len().max(1);
                assert_eq!(list.len(), passed + usize::from(open), "{text}");
                assert_eq!(text.contains("// partial: stack argument"), open, "{text}");
            }
        }
    }
}

/// Each call of `callee` in the body of `text`: the list it is shown with.
fn lists(text: &str, callee: &str) -> Vec<Vec<String>> {
    let body = &text[text.find(") {\n").unwrap()..];
    body.match_indices(&format!("{callee}("))
        .map(|(at, _)| {
            let start = at + callee.len() + 1;
            let (mut depth, mut last, mut found) = (1, start, Vec::new());
            for (step, character) in body[start..].char_indices() {
                match character {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                if depth == 0 || depth == 1 && character == ',' {
                    found.push(body[last..start + step].trim().to_owned());
                    last = start + step + 1;
                }
                if depth == 0 {
                    break;
                }
            }
            found
        })
        .collect()
}

/// `unread_last` takes eight arguments and reads seven. A list that is
/// shorter ends in `?`, and the text is partial; the types of the image
/// change nothing about it.
#[test]
fn an_argument_pushed_under_the_index_of_a_table_is_never_left_out() {
    for image in ["behind_o1.so", "behind_o2.so", "behind_os.so"] {
        for typed in [false, true] {
            let fixture = Fixture::of("passed_arguments", image);
            if typed {
                let loaded = Command::new(env!("CARGO_BIN_EXE_zword"))
                    .env("ZWORD_SYMBOL_PATH", "")
                    .arg("types-load")
                    .arg(&fixture.image)
                    .arg("--store")
                    .arg(&fixture.store)
                    .output()
                    .unwrap();
                assert!(loaded.status.success());
            }
            for function in ["unread_first", "unread_second"] {
                for view in [&[][..], &["--readable"]] {
                    let text = fixture.text(function, view);
                    let [list] = &lists(&text, "unread_last")[..] else {
                        panic!("{image} {typed}: {text}");
                    };
                    // Every argument the callee reads is there.
                    assert!(list.len() >= 7, "{image} {typed}: {text}");
                    assert!(!list[..7].iter().any(|one| one == "?"), "{text}");
                    if list.len() < 8 || list[7] == "?" {
                        assert_eq!(list.last().unwrap(), "?", "{image} {typed}: {text}");
                        assert!(text.contains("// partial: stack arg"), "{image}: {text}");
                    }
                }
            }
        }
    }
}

/// `s->four(a, b, c, d)` stores its last argument in the first stack argument
/// slot, and nothing else says that the call takes it. The text says at the
/// call that it may.
#[test]
fn a_call_through_a_pointer_says_that_a_stored_value_may_be_its_argument() {
    for file in ["fifth_o1.dll", "fifth_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", file);
        for (function, note) in [
            ("hand_all", "(v1 /* 2nd to 5th argument? */)"),
            ("hand_const", "(v1 /* 2nd to 5th argument? */)"),
            ("hand_more", "(? /* 1st to 6th argument? */)"),
            ("jump_on", "2nd to 5th argument? */"),
        ] {
            let text = fixture.text(function, &["--readable"]);
            assert!(text.contains(note), "{file} {function}: {text}");
        }
    }
}

/// A local variable may lie where a fifth argument would: `s->at(p.second)`
/// with `p.first` in the slot. The list is what it is without one, the store
/// stays, and the function is not partial for it. Where the variable is read
/// back, or the slot is written after the call, nothing is said.
#[test]
fn a_local_variable_in_the_place_of_a_fifth_argument_stays_a_store() {
    for file in ["fifth_o1.dll", "fifth_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", file);
        for (function, note) in [
            ("local_inner", true),
            ("local_kept", true),
            ("local_volatile", false),
            ("local_read", false),
            ("local_after", false),
            ("three_only", false),
        ] {
            let text = fixture.text(function, &["--readable"]);
            assert_eq!(
                text.contains("5th argument? */"),
                note,
                "{file} {function}: {text}"
            );
            assert!(!text.contains("// partial: "), "{file} {function}: {text}");
            if note {
                assert!(text.contains(" = rdx;"), "{file} {function}: {text}");
            }
        }
    }
}

/// The note gives the function no parameters: `own_header(Sink *s)` has one,
/// and writes the other registers itself for its last call.
#[test]
fn a_possible_fifth_argument_adds_no_parameter_to_the_header() {
    for file in ["fifth_o1.dll", "fifth_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", file);
        let text = fixture.text("own_header", &["--readable"]);
        assert!(text.contains("5th argument? */"), "{file}: {text}");
        assert!(
            text.contains(" own_header(uint64_t *rcx) {"),
            "{file}: {text}"
        );
    }
}

/// With the PDB the prototypes give the lists, and the note changes none:
/// `s->none()` and `s->at(p.second)` take no fifth argument and get no note,
/// `sink->four(a, b, c, 77)` has one behind the arguments it lacks.
#[test]
fn a_possible_fifth_argument_leaves_the_lists_of_the_prototypes() {
    for file in ["fifth_o1.dll", "fifth_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", file);
        for (function, call) in [
            ("local_kept", "s->__vftable->none(s);"),
            ("local_inner", "s->__vftable->at(s, &p.second[0]);"),
            ("local_after", "s->__vftable->one(s, a);"),
        ] {
            let text = fixture.typed_text(function);
            assert!(text.contains(call), "{file} {function}: {text}");
            assert!(
                !text.contains("th argument? */"),
                "{file} {function}: {text}"
            );
        }
        let text = fixture.typed_text("hand_const");
        assert!(text.contains(" to 5th argument? */"), "{file}: {text}");
    }
}

/// Three of the five or six arguments are found, the last of them because the
/// prototype has a parameter in its register. The rest is still missing, and
/// the call says so.
#[test]
fn a_possible_fifth_argument_stays_behind_a_list_the_prototype_filled() {
    for file in ["fifth_o1.dll", "fifth_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", file);
        for (function, call) in [
            (
                "all_noted",
                "table.five(1, 2, v1 /* 4th to 5th argument? */)",
            ),
            (
                "all_noted_six",
                "t->six(1, 2, v1 /* 4th to 6th argument? */)",
            ),
        ] {
            let text = fixture.typed_text(function);
            assert!(text.contains(call), "{file} {function}: {text}");
        }
        let text = fixture.typed_text("all_noted_slot");
        assert!(
            text.contains("four(s, 1, v1 /* 4th to 5th argument? */)"),
            "{file}: {text}"
        );
    }
}

/// `if (i) registry->holds(i)` tests RDX before it passes it, and nothing in
/// the machine code says that the call takes it: the prototype of the table's
/// slot does, also in the table of a second base. A slot whose function has no
/// such parameter is not given what the register holds.
#[test]
fn a_virtual_call_shows_the_registers_its_prototype_has_parameters_in() {
    for file in ["slots_o1.dll", "slots_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", file);
        for (function, call) in [
            ("hold", "v2->__vftable->holds(v2, v1)"),
            ("second_base", "v2->__vftable->put(v2, v1)"),
            ("own_slot", "v2->__vftable->own(v2, v1)"),
            ("hold_received", "v1->__vftable->holds(v1, i)"),
            ("kind_of", "v1->__vftable->kind_of(v1, k)"),
            ("step", "v2->__vftable->step(v2, v1, by)"),
            ("count", "v1->__vftable->count(v1)"),
            ("right", "v1->__vftable->right(v1)"),
        ] {
            let text = fixture.typed_text(function);
            assert!(text.contains(call), "{file} {function}: {text}");
            assert!(
                !text.contains("the call shows"),
                "{file} {function}: {text}"
            );
        }
        // The number is in XMM1, which the note does not name: still marked.
        let text = fixture.typed_text("weigh");
        assert!(text.contains("the call shows 1 */"), "{file}: {text}");
    }
}

/// A virtual function reads a `bool` from the low byte of its register, and C would
/// give it `v1 != 0` for a register that holds more: 8 bytes with the `bool`
/// in the first, an `int` read as one. A value that is one byte, and one a
/// `char` or an `int` takes the low part of, stand as they are. A call that
/// returns an object in memory keeps its note.
#[test]
fn a_bool_is_passed_as_the_low_byte_of_what_the_register_holds() {
    for file in ["bytes_o1.dll", "bytes_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", file);
        for (function, call) in [
            ("word_flag", "flag(v2, (uint8_t)v1)"),
            ("word_two", "two(v3, v2, (uint8_t)v1)"),
            ("word_mix", "mix(v3, (uint8_t)v1, v2)"),
            ("word_turn", "turn(v2, (enum Switch)(uint8_t)v1)"),
            ("one_flag", "flag(v2, v1"),
            ("word_few", "few(v2, v1)"),
            ("word_many", "many(v2, v1)"),
        ] {
            let text = fixture.typed_text(function);
            assert!(text.contains(call), "{file} {function}: {text}");
        }
        // Not in the list, or not whole.
        for (function, wrong) in [
            ("option_flag", "flag(v2, v1)"),
            ("word_act", "act(v2, v1)"),
            ("received_flag", "flag(v1, n)"),
            ("received_two", "two(v1, i, n)"),
            ("word_made", "made(v2, local_28, "),
        ] {
            let text = fixture.typed_text(function);
            assert!(!text.contains(wrong), "{file} {function}: {text}");
        }
    }
    let text = Fixture::of("passed_arguments", "bytes_o2.dll").typed_text("option_flag");
    assert!(text.contains("flag(v2, (uint8_t)v1)"), "{text}");
}

/// A call passes on what the function received, where its registers still hold
/// that. `add`, `scale` and `low` read what they are given. `told` hands it to
/// code that is not known, and `one` and `last` do not read all of it: with
/// link-time code generation cl passes none then, so those are marked. Not
/// where one way to the call writes the register, nor a pointer for a number.
#[test]
fn a_direct_call_passes_on_what_the_function_received() {
    for file in ["received_o1.dll", "received_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", file);
        for (function, call) in [
            ("add_on", "add(t, by)"),
            ("add_past", "add(t, by)"),
            ("scale_on", "scale(t, /*xmm1*/ by)"),
            ("tell", "told(/*?*/ t, /*?*/ by)"),
            ("tell_next", "told(t->next, /*?*/ by)"),
            ("tell_less", "told(t, by - 1)"),
            ("count_one", "one(/*?*/ t)"),
            ("last_on", "last(t, /*?*/ by, to)"),
            ("low_on", "low(t, by)"),
            ("flag_same", "flag(t, by)"),
        ] {
            let text = fixture.typed_text(function);
            assert!(text.contains(call), "{file} {function}: {text}");
            assert!(
                !text.contains("the call shows"),
                "{file} {function}: {text}"
            );
        }
        for (function, wrong) in [
            ("add_either", "add(t, by)"),
            ("count_next", "one(t)"),
            ("count_next", "one(/*?*/ t)"),
            ("count_address", "count(t)"),
            ("count_address", "count(/*?*/ t)"),
            // The low byte, by a prototype that says `bool`.
            ("flag_on", "flag(t, by)"),
            ("flag_on", "flag(t, /*?*/ by)"),
        ] {
            let text = fixture.typed_text(function);
            assert!(!text.contains(wrong), "{file} {function}: {text}");
        }
        // Never a list with an argument that is not known and no note of it.
        let text = fixture.typed_text("mixed_on");
        let line = text.lines().find(|line| line.contains("mixed(t")).unwrap();
        assert!(
            !line.contains(" ?") || line.contains("; the call shows "),
            "{file}: {text}"
        );
    }
}

/// `say` keeps every register it may have been given, so its code does not say
/// how many a call passes: the conversions of the format string do. What the
/// format does not take stays, and is marked where it was.
#[test]
fn a_format_string_says_which_arguments_its_call_has() {
    for file in ["format_o1.dll", "format_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", file);
        for (function, call) in [
            ("five", "say_at(2, \"%d: %s of %s, %d\\n\", a, b, t->name, "),
            ("looked_at", "say(\"%d and %d\\n\", a, b"),
            ("one", "say(\"got %d\\n\", a"),
            ("chosen", " : \"none\\n\", a, b"),
            ("too_many", "say(\"only %d\\n\", a, t->name, t->kind + 1"),
        ] {
            let text = fixture.typed_text(function).replace("(uint32_t)", "");
            assert!(text.contains(call), "{file} {function}: {text}");
        }
        let five = fixture.typed_text("five");
        assert!(!five.contains("/*?*/"), "{file}: {five}");
        // `(__int64)a` is all of a register, and the text has an `int`: to `...`
        // that is half of one. So is the `0` of a null pointer, and a `5`.
        for (function, call, marked) in [
            (
                "widened",
                "say_at(2, \"%d %d %I64d %d\\n\", a, b, ",
                [true, false],
            ),
            (
                "nothing",
                "say_at(2, \"%d %d %s %d\\n\", a, b, ",
                [true, false],
            ),
            (
                "counted",
                "say_at(2, \"%d %d %lld %d\\n\", a, b, ",
                [true, false],
            ),
            (
                "wide",
                "say_at(2, \"%d %d %I64d %s\\n\", a, b, ",
                [false, false],
            ),
        ] {
            let text = fixture.typed_text(function).replace("(uint32_t)", "");
            let (_, rest) = text
                .split_once(call)
                .unwrap_or_else(|| panic!("{file} {function}: {text}"));
            let rest = rest.split_once(");").unwrap().0;
            let found: Vec<bool> = rest
                .split(", ")
                .map(|one| one.starts_with("/*?*/"))
                .collect();
            assert_eq!(found, marked, "{file} {function}: {text}");
        }
        // A `*` takes one too, and which is not worked out.
        let stars = fixture.typed_text("stars");
        assert!(stars.contains("/*?*/ b, "), "{file}: {stars}");
    }
}

/// `one` has one parameter. What the second register has left over is a
/// negated pointer: two passes had an edit of it, and the text was not made.
#[test]
fn a_left_over_register_with_a_pointer_is_left_out_whole() {
    let line = |function: &str, call: &str| {
        let text = Fixture::of("passed_arguments", "chosen_o1.dll").typed_text(function);
        assert!(text.contains("s->text = "), "{text}");
        assert!(text.contains("return s->name;"), "{text}");
        let mut lines = text.lines().filter(|line| line.contains(call));
        let line = lines.next().unwrap_or_else(|| panic!("{text}")).to_owned();
        assert!(lines.next().is_none(), "{text}");
        line
    };
    let left = line("left", " one(");
    assert!(!left.contains(','), "{left}");
    assert!(!left.contains(" - "), "{left}");
    assert!(left.ends_with(");"), "{left}");
    // A callee that takes it gets it, converted: C negates no pointer.
    let passed = line("passed", " both(");
    assert!(passed.contains(", 0 - (uint64_t)v"), "{passed}");
}

/// The function called before each call left something in every register, and
/// `tell`, which most callees call first, hands them all to `say`. How many the
/// callee takes its prototype says, where its own code hands none on.
#[test]
fn a_prototype_ends_the_list_of_a_callee_that_takes_no_more() {
    for file in ["surplus_o1.dll", "surplus_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", file);
        for (function, callee, wanted) in [
            ("call_none", "Thing::none", "t"),
            ("call_one", "Thing::one", "t, a"),
            ("call_two", "Thing::two", "t, a, b"),
            ("call_pair", "Thing::pair", "t, home_20"),
            // `&r`, where the result goes, is the second.
            ("call_big", "Thing::big", "t, &r, a"),
            ("call_again", "Thing::again", "t, a"),
            ("call_make", "make", "0x18"),
            // Merged with a function of the same prototype.
            ("call_same", "same", "a"),
            ("told", "say", "\"got %d\\n\", a"),
            ("told_two", "say", "\"%s: %d\\n\", \"x\", b"),
            // It hands R8 and R9 to a function of `...`.
            ("call_says", "Thing::says", "t, a, ?"),
            // It jumps through a pointer with RDX, R8 and R9 as they came.
            ("call_leave", "leave", "a, ?"),
            // `say` may be a function that joins strings, and is given more
            // than the format takes, and a format nobody knows.
            ("told_none", "say", "\"done\\n\", ?"),
            ("told_more", "say", "\"only %d\\n\", a, b, ?"),
            ("told_any", "say", "format, a, ?"),
        ] {
            let text = fixture.typed_text(function);
            let list = lists(&text, callee).remove(0).join(", ");
            let list = list.replace("(uint32_t)", "");
            assert_eq!(list, wanted, "{file} {function}: {text}");
        }
        let number = fixture.typed_text("call_number");
        let list = lists(&number, "Thing::number").remove(0);
        assert_eq!(
            list,
            ["t", "(int *)home.home_10", "/*xmm2*/ f"],
            "{file}: {number}"
        );
        // One function of two prototypes: neither says how many it takes.
        for (function, given) in [
            ("call_merged", "a, ?) + 1"),
            ("call_merged_too", "a, b, ?) + 2"),
        ] {
            let text = fixture.typed_text(function).replace("(uint32_t)", "");
            assert!(text.contains(given), "{file} {function}: {text}");
        }
    }
}

/// What a caller computed for itself is still in RDX, R8 or R9 at a call of a
/// function that takes none of them, as the source of both says.
#[test]
fn values_past_a_prototype_are_no_arguments() {
    for file in ["surplus_o1.dll", "surplus_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", file);
        for flags in [&["--readable"][..], &[]] {
            let list = |function: &str, callee: &str| {
                let text = fixture.typed(function, flags);
                let mut lists = lists(&text, callee);
                assert!(!lists.is_empty(), "{file} {function}: {text}");
                let list = lists.remove(0).join(", ").replace("(uint32_t)", "");
                (list, text)
            };
            for (function, callee, wanted) in [
                ("left_values", "Thing::none", "row->owner"),
                ("call_joined", "joined", "row->used, b"),
                // The function calls itself: its header names it first.
                ("Thing::again", "Thing::again", "v1, k"),
                // Another function of that name takes four, and is given four.
                ("call_joined_four", "joined", "v1, b, b + v1, 7"),
            ] {
                let (list, text) = list(function, callee);
                assert_eq!(list, wanted, "{file} {function} {flags:?}: {text}");
            }
            // A structure by value, and a function of two prototypes: the
            // calls stay as they are.
            let (list_of_pair, text) = list("left_pair", "Thing::pair");
            assert!(list_of_pair.ends_with(", b, r9"), "{file}: {text}");
            let (merged, text) = list("left_merged", "merged_too");
            assert!(merged.ends_with(", b, r9"), "{file}: {text}");
        }
        // Callees that hand the third register on as it came, on some way: the
        // third value the source gives them is used. The readable text may
        // leave it out where it says that the callee's code does not agree. In
        // three of them cl puts something of its own in R8 first, at /O1 and
        // /O2 (`mov r8d, ecx; sub r8d, 1` for the switch, `lea r8, [table]`
        // for an index): what the caller left there goes nowhere.
        for name in [
            "if", "call", "else", "loop", "switch", "pointer", "own", "chain", "loaded", "element",
            "index", "entry",
        ] {
            let callee = if name == "own" { "if" } else { name };
            for flags in [&["--readable"][..], &[]] {
                let text = fixture.typed(&format!("gives_{name}"), flags);
                let given = lists(&text, &format!("past_{callee}"));
                assert_eq!(given.len(), 1, "{file} {name}: {text}");
                if ["switch", "index", "entry"].contains(&name) {
                    assert_eq!(given[0].len(), 2, "{file} {name} {flags:?}: {text}");
                    continue;
                }
                let told = !flags.is_empty()
                    && text.lines().any(|line| {
                        line.starts_with("// assumes:")
                            && line.contains("though their code does not show it: past_")
                    });
                assert!(
                    given[0].len() >= 3 || told,
                    "{file} {name} {flags:?}: {text}"
                );
            }
        }
        // The two values RDX may hold are in a variable nothing else reads.
        let readable = fixture.typed("left_join", &["--readable"]);
        assert_eq!(lists(&readable, "make"), [["v1"]], "{file}: {readable}");
        assert!(!readable.contains("v2"), "{file}: {readable}");
        let whole = fixture.typed("left_join", &[]);
        let given = whole.lines().any(|line| line.trim().starts_with("v2 = "));
        let read = lists(&whole, "make")[0].contains(&"v2".to_owned());
        assert_eq!(given, read, "{file}: {whole}");
    }
}

/// A call by Control Flow Guard's dispatch routine is a call through the pointer
/// in RAX, and a wide format has the conversions it shows: the third value the
/// source gives is used by the callees named `gives_`, not by the others.
#[test]
fn a_guarded_call_and_a_wide_format_take_what_they_are_given() {
    for file in ["guarded_o1.dll", "guarded_o2.dll"] {
        let fixture = Fixture::of("passed_arguments", file);
        for flags in [&["--readable"][..], &[]] {
            let given = |function: String, callee: String| {
                let text = fixture.typed(&function, flags);
                let mut given = lists(&text, &callee);
                assert_eq!(given.len(), 1, "{file} {function}: {text}");
                (given.remove(0).len(), text)
            };
            for name in [
                "loaded", "tail", "element", "entry", "kept", "untyped", "chain", "wide", "based",
                "offsets", "beside", "low",
            ] {
                let (count, text) = given(format!("gives_{name}"), format!("past_{name}"));
                let told = !flags.is_empty()
                    && text.lines().any(|line| {
                        line.starts_with("// assumes:")
                            && line.contains("though their code does not show it: past_")
                    });
                assert!(count >= 3 || told, "{file} {name} {flags:?}: {text}");
            }
            for name in ["pair", "brief"] {
                let (count, text) = given(format!("leaves_{name}"), format!("past_{name}"));
                assert_eq!(count, 2, "{file} {name} {flags:?}: {text}");
            }
        }
    }
}
