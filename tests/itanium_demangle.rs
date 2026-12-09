//! The Itanium decoder (`classes::demangle`) against c++filt on every
//! Itanium symbol of self-built objects: the LLVM libc++ and libc++abi
//! archives zig 0.17.1 builds for x86_64-linux-gnu and x86_64-windows-gnu
//! (tests/fixtures/demangle/README.md). Each decoded name must read exactly
//! as c++filt prints it, nearly all must decode, and damaged names must be
//! refused without a panic.

use std::io::Read;

use zword::classes::demangle::itanium_symbol;

fn corpus() -> Vec<(String, String)> {
    let mut text = String::new();
    flate2::read::GzDecoder::new(&include_bytes!("fixtures/demangle/libcxx-symbols.tsv.gz")[..])
        .read_to_string(&mut text)
        .unwrap();
    text.lines()
        .map(|line| {
            let (mangled, expected) = line.split_once('\t').expect("mangled<TAB>c++filt");
            (mangled.to_owned(), expected.to_owned())
        })
        .collect()
}

#[test]
fn itanium_symbols_read_as_cxxfilt_prints_them() {
    let corpus = corpus();
    assert!(corpus.len() > 4_000, "{}", corpus.len());
    let mut undecoded = Vec::new();
    let mut different = Vec::new();
    for (mangled, expected) in &corpus {
        match itanium_symbol(mangled) {
            Some(symbol) if symbol.text == *expected => {}
            Some(symbol) => different.push(format!(
                "{mangled}\n  ours:     {}\n  c++filt:  {expected}",
                symbol.text
            )),
            None => undecoded.push(mangled.as_str()),
        }
    }
    assert!(
        different.is_empty(),
        "{} of {} differ:\n{}",
        different.len(),
        corpus.len(),
        different[..different.len().min(20)].join("\n")
    );
    // A name left undecoded is shown raw, never wrong; few may be.
    assert!(
        undecoded.len() * 200 <= corpus.len(),
        "{} of {} undecoded: {:?}",
        undecoded.len(),
        corpus.len(),
        &undecoded[..undecoded.len().min(20)]
    );
}

/// Truncated and altered names: refused or decoded, never a panic, and a
/// decoded text is never empty.
#[test]
fn damaged_itanium_symbols_are_refused_without_a_panic() {
    let corpus = corpus();
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for (mangled, _) in corpus.iter().step_by(3) {
        let bytes = mangled.as_bytes();
        let cut = 2 + (next() as usize) % (bytes.len() - 1);
        let mut variants = vec![mangled[..cut.min(bytes.len())].to_owned()];
        let mut altered = bytes.to_vec();
        let at = 2 + (next() as usize) % (bytes.len() - 2);
        altered[at] = b"0123456789ESNIJTZ_St"[(next() as usize) % 20];
        variants.push(String::from_utf8(altered).unwrap());
        variants.push(format!("{mangled}{}", &mangled[2..]));
        for variant in variants {
            if let Some(symbol) = itanium_symbol(&variant) {
                assert!(!symbol.text.is_empty(), "{variant}");
            }
        }
    }
}
