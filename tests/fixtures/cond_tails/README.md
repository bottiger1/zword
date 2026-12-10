# cond_tails

Conditional jumps to the start of another function (a tail call taken when
the condition holds) and conditional jumps that only look like one. Built by
`build.sh` with zig 0.17.1; the build is reproducible. None of the images is
ever run.

| File | From | SHA-256 |
|---|---|---|
| `ctails.so` | `ctails.c`, `zig cc -target x86_64-linux-gnu -O2 -fomit-frame-pointer -fvisibility=hidden`, stripped | `cbef62e4c4d0b8b7efd2d3c5a3a81ea4546eace2ef9e1f4c78341b837c982ea8` |
| `ctails.dll` | `ctails.c`, `zig cc -target x86_64-windows-gnu -O2 -fomit-frame-pointer -fvisibility=hidden`, stripped | `42d231e3ebe322de958ce0e696aacf9fe793539e85e14d6caa6b8196c8a47021` |
| `parts.so` | `parts_elf.s`, stripped | `42a52a5b7f867e35dce0f41360114e660ffe8ed962e30274b5af7e8dd56aab58` |
| `parts_sym.so` | `parts_elf.s`, with its symbol table | `00f981a2e9c4eb24851f4d845e495cf4ad23748927684d8373ad2545fc97ddaf` |
| `parts.exe` | `parts_pe.s` (unwind data written by hand) | `5628ddfd9e6e5e78414aadeea498732a1e79f6a0e0c73a0c52c803e80148c0c5` |
| `part_reads.dll` | `part_reads_pe.s` (unwind data written by hand) | `a332a4f9cca19d25ebd2dfdb2d7b3551a06b238fab1cc3629564696e8785e144` |

`ctails.so` and `ctails.dll`:

| Function | ELF | PE | Code |
|---|---|---|---|
| `scale` | 0x14a0 | 0x180001000 | exported; a loop; in the PE image a row of its own |
| `twice` | 0x1550 | 0x1800010a0 | exported leaf (no PE row) |
| `hidden` | 0x1560 | 0x1800010b0 | leaf without symbol or export (an ELF unwind row only) |
| `pick` | 0x1570 | 0x1800010c0 | `jge scale` with nothing pushed |
| `pick_leaf` | 0x1590 | 0x1800010d0 | `js twice` |
| `pick_hidden` | 0x15a0 | 0x1800010e0 | `jg hidden` |

`parts.so` and `parts_sym.so` (the same code):

| Function | Address | Code |
|---|---|---|
| `lookup` | 0x139c | `ja lookup.cold` with nothing pushed; the part is `ud2` |
| `fetch` | 0x13a7 | `je fetch.cold`; the part jumps back into `fetch` |
| `wrap` | 0x13b0 | `jne lookup`, an exported function |
| `lookup.cold` | 0x13be | own unwind row in the state of a function entry |
| `fetch.cold` | 0x13c0 | as above |

`parts.exe`:

| Function | Address | Code |
|---|---|---|
| `near_part` | 0x140001030 | `jne` with nothing pushed to 0x140001099, a row chained to its own |
| `framed` | 0x140001040 | `jne target` with `rbx` pushed and 32 bytes allocated |
| `shared` | 0x140001060 | `jne` to code after its row that has no row of its own |
| `leaves` | 0x140001070 | `jne target` with nothing pushed |
| `falls` | 0x140001080 | `jne target`, and falls through into `target` |
| `target` | 0x140001089 | a row of its own |

`part_reads.dll`: `squares` (0x180001010) jumps with nothing allocated to
`squares_part` (0x180001030), which has an unchained row of its own, so the
row proves a function starts there and the jump is a tail call. The part
reads EAX, which `squares` computed and no convention passes; the call is
shown with the convention's arguments only, as for any callee (the
`microsoft_x64` assumption). MSVC gives such a separated part a chained
row.
