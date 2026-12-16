# byte_merge

Byte flags and byte arguments kept in registers whose other bits the code
never sets, for `tests/onecall.rs`, from three compilers. `build.sh`
builds them from `bytes.c`; each build is reproducible. The images are
never run.

| File | From | SHA-256 |
|---|---|---|
| `bytes_gcc.so` | gcc 13.3 `-O2 -fvisibility=hidden -shared -fPIC -nostdlib -s` | `f2fe4b2d9f36beab81981981c6a2b31b96d7fd9caf87042c3450072306a44e9e` |
| `bytes_clang.so` | zig cc 0.17.1 `-target x86_64-linux-gnu -O2`, same flags | `6141b6f19ba1aaf4daaefcf4c543bb38a59ce2e18ffc4bdf69374a9e656825e3` |
| `bytes_cl.dll` | cl 19.50 `/O2 /GS- /Brepro`, link `/DLL /NOENTRY /NODEFAULTLIB /Brepro` | `d2a1a1b59626f690a1886e61cbe6fdc5d1be3e2482867ec2a67028690f694970` |

| Function | gcc | clang | cl | Code |
|---|---|---|---|---|
| `bt_once` | 0x1000 | 0x1590 | 0x180001100 | a flag set in some branches and tested; clang keeps it in the register a call returned in, and the function may return it |
| `bt_keep` | 0x10e0 | 0x1640 | 0x1800010e0 | the low byte of a parameter replaced, the value returned whole |
| `bt_store` | 0x1100 | 0x1660 | 0x180001220 | the low byte replaced on one path, the value stored whole |
| `bt_join` | 0x1120 | 0x1680 | 0x1800010a0 | gcc: `mov al, 1` over a product on one path, only the low byte read after the join |
| `bt_scan` | 0x1150 | 0x16b0 | 0x1800011d0 | a flag set in a loop after a call; clang writes it over the call's result |
| `bt_pass` | 0x11b0 | 0x1710 | 0x1800011b0 | a `bool` argument from a comparison through a pointer with no prototype; cl writes only DL |
| `bt_after` | 0x11d0 | 0x1730 | 0x180001060 | a `bool` argument after a call |
| `bt_across` | 0x1210 | 0x1760 | 0x180001000 | a flag set in a loop that calls, kept across a later call; cl keeps it in SIL over RSI's entry value, clang over a call's result |
