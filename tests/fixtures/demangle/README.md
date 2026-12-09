# demangle

`libcxx-symbols.tsv.gz`: every distinct Itanium (`_Z`) symbol, defined or
referenced, of the LLVM libc++ and libc++abi 22.1.8 archives that zig 0.17.1
builds for `x86_64-linux-gnu` and `x86_64-windows-gnu` (the archives
`signatures/build.sh` reads), one per line as `<mangled>\t<c++filt text>`,
the text from GNU c++filt 2.46 (binutils). Names c++filt leaves unchanged are
omitted. 4,513 lines; gzip -n -9.
