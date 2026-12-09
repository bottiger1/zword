# libsig_musl

`musl.elf` is built by `build.sh` from `musl.c` with zig 0.17.1
(`zig cc -target x86_64-linux-musl -O2 -fno-builtin -static -s`): a static,
stripped x86-64 ELF whose C library functions come from the musl that zig
bundles, which the shipped `musl-x86_64-linux` signature set describes.
Never run. SHA-256 `cfaccfd436909845a1df13eb75bcb245501bb3726779ab5fe79867acaecd63e8`.
