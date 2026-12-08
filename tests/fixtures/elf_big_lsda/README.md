# elf_big_lsda

`big.so` is built by `build.sh` from `big.cpp` with zig 0.17.1 (`zig c++
-target x86_64-linux-gnu -O2`, stripped). The build is reproducible.
One function, `many`, makes 1,200 guards and calls
an imported function after each, so every call has a landing pad of its own
and the function's call-site table is larger than 4 KiB.
