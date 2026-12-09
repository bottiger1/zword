//! The signature sets zword ships, applied to a binary when it is imported.
//!
//! `signatures/*.zls.gz` are built by `signatures/build.sh` from the
//! runtimes zig 0.17.1 bundles and links into x86-64 Linux and Windows
//! (MinGW ABI) programs (musl, LLVM libc++ and libc++abi, zig's
//! compiler_rt and C library functions) and from zlib 1.3.1; their
//! licences permit it (see `licenses/signatures/README.md`). Sets of runtimes whose licences leave that to
//! the user (glibc, libgcc, libstdc++, the MSVC runtime) are not shipped:
//! `zword libsig-build --system` builds them from the user's toolchain.
//!
//! A shipped set is used like a stored one: by `apply_signatures` unless
//! the caller names sets, and when `zword import` or a sweep command given
//! a path imports a binary, unless [`ENV`] is `0` (or `zword import
//! --no-library-signatures`). One-call commands and MCP tools do not apply
//! on import: matching needs the function index, which their time budget
//! governs.

use std::{
    io::Read,
    path::Path,
    sync::{Arc, OnceLock},
};

use serde_json::Value;

use super::{ApplyOptions, format::MAX_SET_BYTES, matcher::LoadedSet, stored};

/// `0` turns off applying signatures when a binary is imported.
pub const ENV: &str = "ZWORD_LIBRARY_SIGNATURES";

/// The shipped sets, gzip compressed.
const SETS: &[(&str, &[u8])] = &[
    (
        "musl-x86_64-linux",
        include_bytes!("../../signatures/musl-x86_64-linux.zls.gz"),
    ),
    (
        "libc++-x86_64-linux",
        include_bytes!("../../signatures/libc++-x86_64-linux.zls.gz"),
    ),
    (
        "libc++abi-x86_64-linux",
        include_bytes!("../../signatures/libc++abi-x86_64-linux.zls.gz"),
    ),
    (
        "compiler_rt-x86_64-linux",
        include_bytes!("../../signatures/compiler_rt-x86_64-linux.zls.gz"),
    ),
    (
        "zlib-x86_64-linux",
        include_bytes!("../../signatures/zlib-x86_64-linux.zls.gz"),
    ),
    (
        "zigc-x86_64-linux",
        include_bytes!("../../signatures/zigc-x86_64-linux.zls.gz"),
    ),
    (
        "libc++-x86_64-windows",
        include_bytes!("../../signatures/libc++-x86_64-windows.zls.gz"),
    ),
    (
        "libc++abi-x86_64-windows",
        include_bytes!("../../signatures/libc++abi-x86_64-windows.zls.gz"),
    ),
    (
        "compiler_rt-x86_64-windows",
        include_bytes!("../../signatures/compiler_rt-x86_64-windows.zls.gz"),
    ),
    (
        "zlib-x86_64-windows",
        include_bytes!("../../signatures/zlib-x86_64-windows.zls.gz"),
    ),
    (
        "zigc-x86_64-windows",
        include_bytes!("../../signatures/zigc-x86_64-windows.zls.gz"),
    ),
];

fn decode(compressed: &[u8]) -> anyhow::Result<LoadedSet> {
    let mut text = String::new();
    flate2::read::GzDecoder::new(compressed)
        .take(MAX_SET_BYTES)
        .read_to_string(&mut text)?;
    stored::loaded_from_text(&text)
}

/// The shipped sets, decoded once. A set that does not decode (it cannot:
/// a test checks every one) is left out.
pub fn sets() -> &'static [Arc<LoadedSet>] {
    static DECODED: OnceLock<Vec<Arc<LoadedSet>>> = OnceLock::new();
    DECODED.get_or_init(|| {
        SETS.iter()
            .filter_map(|(_, compressed)| decode(compressed).ok().map(Arc::new))
            .collect()
    })
}

/// Whether importing applies signatures (see [`ENV`]).
pub fn enabled() -> bool {
    std::env::var_os(ENV).is_none_or(|value| value != "0")
}

/// Apply the shipped sets and the store's sets that fit to a binary that
/// has never had signatures applied (or cleared). Returns the apply
/// answer, or `None` when turned off, already applied, or when matching
/// failed (a failure leaves the binary as it was: a missing name is never
/// evidence).
pub fn apply_on_import(root: &Path, binary_id: &str) -> Option<Value> {
    if !enabled() || stored::revision(root, binary_id).ok()? != 0 {
        return None;
    }
    let open = || {
        let snapshot = crate::store::open_snapshot(root, binary_id)?;
        let image = crate::lookup::open_image(&snapshot, |path| {
            crate::native_view::ImageSource::resolve_in_store(root, path)
        })?;
        Ok((snapshot, image))
    };
    let session = crate::onecall::Session::new(root, binary_id, &open);
    let options = ApplyOptions {
        limit: 1,
        ..ApplyOptions::default()
    };
    super::apply(&session, &options).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every shipped set decodes, names its source by what it is, and is
    /// for x86-64 code of the object format its file name says.
    #[test]
    fn shipped_sets_decode() {
        for (name, compressed) in SETS {
            let loaded = decode(compressed).unwrap_or_else(|error| panic!("{name}: {error:#}"));
            let header = &loaded.set.header;
            assert_eq!(
                header.arch,
                Some(super::super::format::Arch::X86_64),
                "{name}"
            );
            let format = if name.ends_with("-windows") {
                "coff"
            } else {
                "elf"
            };
            assert_eq!(header.object_format, format, "{name}");
            assert!(!header.source.starts_with('/'), "{name}: {}", header.source);
            assert!(!loaded.set.signatures.is_empty(), "{name}");
        }
        assert_eq!(sets().len(), SETS.len());
    }
}
