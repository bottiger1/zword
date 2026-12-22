# float_points

Pointers to floats and doubles, and pointers that only look like ones, for
`tests/onecall.rs`. Built by `build.sh` from `points.c`; no runtime
libraries, no debug information. No image is ever run.

| File | Compiler | SHA-256 |
|---|---|---|
| `points.dll` | MSVC 19.50 `/O2` | `9257fb5ed460ec98c3854ccc912ba778adf2c113b55ff9158c28a7689fdc2e1c` |
| `points.so` | gcc 13 `-O2` | `08d692aab22ad167d18817c06651408102724dccdb89aa1aca2f46ab0c68955a` |

| Function | Code |
|---|---|
| `dot3`, `back` | elements at constant indices, below zero too |
| `cell` | one element of a row of three, its index computed in place |
| `row`, `rowd`, `grid` | several elements of one row: a pointer in a variable |
| `bits` | an element read as a number and as an integer |
| `clear` | two elements cleared by one store of 8 bytes |
| `mixed`, `tag` | structures with an integer: no array |
| `pair` | two floats moved as one 8-byte integer |
| `scale`, `sum` | loops |
