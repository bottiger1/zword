//! `setjmp` linked into a stripped image has no name; its callers are known by
//! its code (`tests/fixtures/returns_twice/twice.c`).

#[path = "common/named_exports.rs"]
mod exports;
#[path = "common/native_fixtures.rs"]
mod fixtures;

/// The callers of each image, from the linker's symbols: of `setjmp` with a
/// global buffer, with one of the frame, and of `sigsetjmp`.
const IMAGES: [(&str, [u64; 3]); 3] = [
    ("glibc_o2", [0x40_1050, 0x40_10b0, 0x40_1120]),
    ("glibc_o0", [0x40_1000, 0x40_105f, 0x40_10da]),
    ("musl_o2", [0x100_1610, 0x100_1660, 0x100_16c0]),
];

/// `v` changes after `setjmp` returned 0, and the second return reads it: the
/// return is a load of the slot, which holds what `may_jump` was called with,
/// not the value stored before the call.
#[test]
fn a_variable_changed_between_the_returns_is_read_again() {
    let store = fixtures::Scratch::new("returns_twice");
    for (name, callers) in IMAGES {
        for (function, factors) in callers.into_iter().zip([(3, 5), (7, 9), (0xb, 0xd)]) {
            let image = format!("returns_twice/{name}");
            let text = exports::body(&exports::decompile(
                &store.0,
                &image,
                &format!("0x{function:x}"),
                &[],
            ));
            let returned = text
                .lines()
                .filter_map(|line| line.split("return ").nth(1))
                .map(|value| value.trim_start_matches("/*?*/ ").trim_end_matches(';'))
                .find(|value| value.starts_with("local_") || value.contains("(rsp - "))
                .unwrap_or_else(|| panic!("{name}: no return of a slot\n{text}"));
            // Both values are stored there, in order.
            let stores: Vec<_> = text
                .lines()
                .filter_map(|line| line.trim().strip_prefix(&format!("{returned} = ")))
                .collect();
            assert_eq!(stores.len(), 2, "{name}: {returned}\n{text}");
            let times = |factor: u32| {
                if factor < 10 {
                    format!("* {factor};")
                } else {
                    format!("* 0x{factor:x};")
                }
            };
            assert!(stores[0].ends_with(&times(factors.0)), "{name}:\n{text}");
            assert!(stores[1].ends_with(&times(factors.1)), "{name}:\n{text}");
        }
    }
}
