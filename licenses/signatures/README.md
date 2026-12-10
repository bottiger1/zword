# Signature set sources

The library signature sets in `signatures/` hold, per function, a masked
32-byte prefix, a hash of the masked body, references and the symbol name.
They are built by `signatures/build.sh` from these sources; their notices are
kept here.

| Sets | Source | Licence | Notice (SHA-256 of the upstream file) |
|---|---|---|---|
| `musl-x86_64-linux` | musl as bundled with zig 0.17.1 (`lib/libc/musl`), built by zig for `x86_64-linux-musl` | MIT | `musl-zig-0.17.1-COPYRIGHT.txt` (f9bc4423732350eb0b3f7ed7e91d530298476f8fec0c6c427a1c04ade22655af) |
| `libc++-*`, `libc++abi-*` | LLVM libc++ and libc++abi 22.1.8 as bundled with zig 0.17.1, built by zig for `x86_64-linux-gnu` and `x86_64-windows-gnu` | Apache-2.0 WITH LLVM-exception | `llvm-libcxx-22.1.8-LICENSE.txt` (539dd7aed86e8a4f12cbdd0e6c50c189c7d74847e4fecc64ce2c6ee3a01da38b), `llvm-libcxxabi-22.1.8-LICENSE.txt` (e2b35be49f7284a45b7baca8fc7b3ab7440e7902392b2528a457816b5bb2a15c) |
| `compiler_rt-*`, `zigc-*` | zig 0.17.1's compiler_rt and its C library functions (zigc), built by zig for those targets | MIT | `zig-0.17.1-LICENSE.txt` (5c537d6853e005298a285d508cff9ac7192cea23576c840d485b2b586a7ff177) |
| `zlib-*` | zlib 1.3.1 (`zlib-1.3.1.tar.gz`, SHA-256 9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23), compiled with `zig cc -O2` 0.17.1 | zlib | `zlib-1.3.1-LICENSE.txt` (845efc77857d485d91fb3e0b884aaa929368c717ae8186b66fe1ed2495753243) |

Each set's `set` line records the SHA-256 of the archive it was built from
(`source_sha256`). To check a shipped set, run `signatures/build.sh` with
zig 0.17.1 and compare: the function rows (every line after the `set` line)
are the same in every build, and so are the archive digests of the Linux
musl, libc++, libc++abi, compiler_rt and zlib sets. The archives of the
zigc sets and of every Windows set hold bytes that change from build to
build (two builds on one machine, in the same directory, differ there), so
their digests name the archives of the build that made the shipped files,
and their rows are what a rebuild checks.

zig's `compiler_rt` is zig's own implementation of the compiler runtime
(the routines LLVM's compiler-rt builtins provide), which is what zig links;
LLVM's compiler-rt sources are not bundled with zig. The musl version is the
one zig 0.17.1 bundles; zig does not record it in the bundled sources, so
the sets give the zig version.
