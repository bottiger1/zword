# float_moves

Structures of floats and integers whose fields are also copied several at a
time, read by the byte or passed by address, for `tests/onecall.rs`. Built by
`build.sh` from `moves.c`; no runtime libraries, no debug information. No
image is ever run.

| File | Compiler | SHA-256 |
|---|---|---|
| `moves.dll` | MSVC 19.50 `/O2` | `84b26393a95b286d75cd43ea7d4952ada0dc88d381c511c8c534736a85e78d35` |
| `moves.so` | gcc 13 `-O2` | `7876e68ad834d26b44a238d6b6cb21c420a22de1b164d7b4d662152e6699f19c` |

| Function | Code |
|---|---|
| `place` | four floats moved as 16 bytes, two of them read as numbers too |
| `two` | two floats moved as 8 bytes and read as numbers |
| `low` | an integer read whole and by one byte |
| `measure` | the addresses of two fields passed to `length2` |
| `walk` | a loop over an array of the structures: the pointer is no single one |
| `pick` | an element at a variable distance |
