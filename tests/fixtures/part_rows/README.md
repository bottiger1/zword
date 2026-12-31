# part_rows

`parts.c` built by `build.sh` as `parts.dll` with MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and as `parts.so` with gcc 14.2.0 (`-O2`).
Synthetic names only; never run. SHA-256:

| File | SHA-256 |
|---|---|
| `parts.dll` | `2c8fc43988e235b1790a314a53ac2311455f88dc898c2fbc727eb38e7db532d2` |
| `parts.so` | `0894f73845f04a4009376fb7b306e00bf4635855c44e20862c37753fe3f167d7` |

Rows of the unwind tables that are parts of a function (`objdump -p`,
`readelf --debug-dump=frames`):

| Range | Function | What it is |
|---|---|---|
| 0x1800010af..0x180001128 | `start` | what a test of the address of `ready` leads to: the image decides it, and the code does not run |
| 0x180001128..0x180001133 | `start` | the end of the function |
| 0x180001188..0x1800011f3 | `walk` | the loop, with more saved registers |
| 0x1800011f3..0x1800011fe | `walk` | the end of the function |
| 0x1044..0x1063 | `walk` | the call of `complain`, over which it keeps a value in the frame |
| 0x1063..0x1087 | `reserve` | the error path |
| 0x1087..0x10e0 | `start` | what the test of the address leads to |
