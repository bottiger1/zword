//! What a call's argument list shows of registers that only hold what code
//! before the call left there, on `tests/fixtures/leftover_arguments`: C++
//! built by MSVC (/O2) and g++ (-O2), its source beside it. The expected
//! lists are the source's calls, and what `objdump -d` shows in the
//! registers before each.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture {
    image: PathBuf,
    store: PathBuf,
}

impl Fixture {
    fn new(file: &str) -> Self {
        Self::of("leftover_arguments", file)
    }

    fn of(directory: &str, file: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            image: Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(directory)
                .join(file),
            // The store refuses redirected roots.
            store: std::env::temp_dir().canonicalize().unwrap().join(format!(
                "zword-leftover-arguments-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )),
        }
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

const UNREAD: &str = "listed arguments the callee does not use, in registers read or passed on before the call (left over, or ignored by the callee): ";

/// A callee proven not to use a register: the default text keeps the
/// argument and names the callee, the readable view moves a value read
/// before the call into a comment. One set for the call alone stays, also
/// where the callee ignores it.
#[test]
fn a_register_the_callee_does_not_use_is_named_and_kept() {
    let msvc = Fixture::new("leftover.dll");
    // `two` (0x180001660) stores RCX and RDX and reads nothing else;
    // `fill` loads through R8 before its first call, which keeps R8: it
    // still holds what `fill` received, and is none of the arguments.
    msvc.check(
        "fill",
        &["sub_180001660(v3 + v2, rdx) "],
        &["sub_180001660(v3 + v2, rdx);"],
    );
    // `ignores(a, b, 77)`: a real argument.
    msvc.check(
        "passes_ignored",
        &["(rcx, rdx, 0x4d)"],
        &["(rcx, rdx, 0x4d)"],
    );
    assert!(!msvc.text("passes_ignored", &[]).contains(UNREAD));
    // `ignores(b, a, n * 3)`, the product tested before: the code is that
    // of a leftover, so the readable view may take it for one. The value
    // stays at the call.
    msvc.check(
        "passes_ignored_twice",
        &["(rdx, rcx, v1)"],
        &["(rdx, rcx /*~ not read by the callee: r8 v1 */)"],
    );
    // `sum(3, a, b, *p)`, variadic: the callee stores all four registers.
    msvc.check(
        "variadic",
        &["v1 = *r8;", "(3, rcx, rdx, v1)"],
        &["(3, rcx, rdx, v1)"],
    );
    let gcc = Fixture::new("leftover_gcc.so");
    gcc.check(
        "passes_ignored_twice",
        // RDX is also the second result register, so nothing proves that
        // `ignores` leaves it unread, and nothing that it reads it: the
        // product tested before is doubtful. 0x4e is set for its call.
        &["ignores(rsi, rdi, /*?*/ v1)", "ignores(rdi, rsi, 0x4e)"],
        &["ignores(rsi, rdi, /*?*/ v1)", "ignores(rdi, rsi, 0x4e)"],
    );
    gcc.check(
        "forwards",
        &["four(rdi, rsi, rdx, rcx)"],
        &["four(rdi, rsi, rdx, rcx)"],
    );
}

/// A `?` after a call's arguments stands for stack arguments left by an
/// earlier call. Under Microsoft x64 there are none where a register before
/// them is shown not to be set.
#[test]
fn a_call_with_an_unset_register_passes_nothing_on_the_stack() {
    let kept = Fixture::of("kept_registers", "kept.dll");
    // `one(state[1])`: the call through a pointer before it leaves nothing
    // in RDX, R8 and R9, which `one` leaves in place for the function it
    // jumps to.
    kept.check(
        "one_after",
        &["sub_180001120(g_180003018) "],
        &["sub_180001120(g_180003018);"],
    );
    // After `quiet_too`, which leaves them alone, they may be arguments.
    kept.check("one_after_quiet", &[", ?)"], &[", ?)"]);
    let msvc = Fixture::new("leftover.dll");
    // `release(r)` after `seven(r, 2, 3, 4, ...)`, which writes none of
    // the registers: 2, 3 and 4 may be meant for both calls.
    msvc.check(
        "release_after",
        &["(rcx, 2, 3, 4, 5, 6, 7) /* arguments inferred */, ?)"],
        &["(rcx, 2, 3, 4, 5, 6, 7), ?)"],
    );
    // `release5(r, 2, 3, 4, 5)`: every register is set, and the sixth
    // argument `seven` was given may be handed on.
    msvc.check(
        "release5_after",
        &[", 2, 3, 4, 5, ?)"],
        &[", 2, 3, 4, 5, ?)"],
    );
    // System V passes a structure by value on the stack whatever the
    // registers hold.
    let gcc = Fixture::new("leftover_gcc.so");
    gcc.check("release_after", &[", ?)"], &[", ?)"]);
}

/// The stack probe takes its size in RAX and no argument.
#[test]
fn the_stack_probe_takes_no_arguments() {
    Fixture::new("leftover.dll").check("big_frame", &["__chkstk()"], &["__chkstk()"]);
}

/// Virtual calls after a dispatch through a table of offsets from the
/// image's base (MSVC) or a test for the likely target (g++), each of which
/// leaves an address in an argument register; and one that passes a table.
#[test]
fn an_address_left_by_a_dispatch_is_no_argument_of_a_virtual_call_as_a_guess() {
    let msvc = Fixture::new("leftover.dll");
    // `s->area(k)` after a switch.
    msvc.check(
        "switch_then_virtual",
        &[
            "(rcx, rdx, /*?*/ (uint64_t)&__ImageBase /* 0x180000000 */)",
            "listed arguments that may only be left over from reading a table by its base address: 0x180000000",
        ],
        &["(rcx, rdx /*~ left over: r8 (uint64_t)&__ImageBase */)"],
    );
    // `s->with(a, b, weights)`: the table is an argument.
    msvc.check("passes_table", &[", &g_180003140)"], &[", &g_180003140)"]);
    let gcc = Fixture::new("leftover_gcc.so");
    let default = gcc.text("plain_virtual", &[]);
    let call = default
        .lines()
        .find_map(|line| line.split_once("(*v1)(rdi, rsi, "))
        .unwrap_or_else(|| panic!("{default}"))
        .1;
    let likely = &call[..call.find(')').unwrap()];
    let likely = likely
        .strip_prefix("/*?*/ ")
        .unwrap_or_else(|| panic!("{default}"));
    assert!(default.contains(&format!("v1 == {likely}")), "{default}");
    gcc.check(
        "plain_virtual",
        &[],
        &[&format!("(*v1)(rdi, rsi /*~ left over: rdx {likely} */)")],
    );
    let table = gcc.text("passes_table", &["--readable"]);
    assert!(table.contains("(*v1)(rdi, rsi, rdx, "), "{table}");
}

/// The callee reads its parameters after a call of a function that leaves
/// their registers alone, itself and through all it calls: the fourth value,
/// also compared before the call, is an argument.
#[test]
fn a_register_read_after_a_call_that_keeps_it_is_used() {
    let msvc = Fixture::of("kept_registers", "kept.dll");
    let gcc = Fixture::of("kept_registers", "kept_gcc.so");
    for function in ["calls_one", "calls_two", "calls_many"] {
        for (fixture, pointer) in [(&msvc, "rcx"), (&gcc, "rdi")] {
            for flags in [&[][..], &["--readable"][..]] {
                let text = fixture.text(function, flags);
                assert!(!text.contains(UNREAD), "{function}: {text}");
                let list = ["field_0", "field_8", "field_18"]
                    .map(|field| format!("{pointer}->{field}"))
                    .join(", ");
                for part in [
                    &format!("v1 = {pointer}->field_10;"),
                    &format!("({list}, v1)"),
                ] {
                    assert!(text.contains(part), "{function}: {text}");
                }
            }
        }
    }
    // `drops` ignores its fourth parameter, and overwrites R9 with an
    // argument of the call that follows.
    msvc.check(
        "calls_drops",
        &[&format!("{UNREAD}sub_1800010a0 r9")],
        &["/*~ not read by the callee: r9 v1 */"],
    );
}

/// Overloads print alike: what is proven of one says nothing of the other,
/// and the clause tells which it means.
#[test]
fn a_callee_is_named_by_its_address_where_another_has_its_name() {
    let gcc = Fixture::of("kept_registers", "kept_gcc.so");
    // `take(u64)` stores RDI alone; `take(u64, const u64 *)` loads through
    // RSI. `nm` gives the address of the first.
    let clause = format!("{UNREAD}take@0x");
    for flags in [&[][..], &["--readable"][..]] {
        let text = gcc.text("overloads", flags);
        let after = text
            .split_once(&clause)
            .unwrap_or_else(|| panic!("{text}"))
            .1;
        assert!(after.starts_with("1180 rsi\n"), "{text}");
        assert!(!text.contains("not read by the callee"), "{text}");
        for field in ["field_18", "field_8"] {
            assert!(text.contains(&format!("take(rdi->{field}, v1)")), "{text}");
        }
    }
}

/// A register no instruction of the function set since an earlier call may
/// still hold an argument, where that call is not shown to destroy it: the
/// mark for further arguments stays. (R9 holds `d` from the entry on; the
/// source passes five arguments.)
#[test]
fn a_register_an_earlier_call_may_have_kept_is_not_unset() {
    let msvc = Fixture::of("kept_registers", "kept.dll");
    for (function, call) in [
        ("fourth_stays", ", 3, 4, /*?*/ r9, rcx, ?)"),
        ("five_after_five", "(1, 2, 3, /*?*/ r9, 5, ?)"),
    ] {
        msvc.check(function, &[call], &[call]);
    }
}
