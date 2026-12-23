# float_moves

Structures of floats and integers whose fields are also copied several at a
time, read by the byte or passed by address, for `tests/onecall.rs`. Built by
`build.sh` from `moves.c`; no runtime libraries, no debug information. No
image is ever run.

| File | Compiler | SHA-256 |
|---|---|---|
| `moves.dll` | MSVC 19.50 `/O2` | `6522d24c2178e5799b82d4a7f183054971b9f94b20419dba54960abf04e118ae` |
| `moves.so` | gcc 13 `-O2` | `80e2ea69f7144dfc0cad9d8626c536600df45870f71d1908ac9db5130ad7bbe4` |

| Function | Code |
|---|---|
| `place` | four floats moved as 16 bytes, two of them read as numbers too |
| `two` | two floats moved as 8 bytes and read as numbers |
| `low` | an integer read whole and by one byte |
| `measure` | the addresses of two fields passed to `length2` |
| `walk` | a loop over an array of the structures: the pointer is no single one |
| `pick` | an element at a variable distance |
| `half`, `twice` | a `double` handed over, and returned by the function called |
