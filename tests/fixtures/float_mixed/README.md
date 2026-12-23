# float_mixed

Arrays of words that are numbers in one element and integers in another, for
`tests/onecall.rs`. Built by `build.sh` from `cells.c`; no runtime libraries,
no debug information. No image is ever run.

| File | Compiler | SHA-256 |
|---|---|---|
| `cells.dll` | MSVC 19.50 `/O2` | `7aa2e65e92a7e5662ba31672492d0b446575bf0f929ff24e801fc5f44fa3b969` |
| `cells.so` | gcc 13 `-O2` | `6cd51e045c51d4b77e2b783984f6bd3e7c016adf472dd18b673e1299e3db464f` |

| Function | Elements through one pointer |
|---|---|
| `most` | three numbers, one integer |
| `tie` | one number, one integer |
| `least` | one number, two integers |
| `copied` | four numbers, one integer, one copied by an integer register |
