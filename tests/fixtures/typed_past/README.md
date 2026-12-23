# typed_past

`past.cpp` built by `build.sh`: `past.dll` with `past.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2`,
identical functions folded) under Wine with msvc-wine, without the C runtime. Synthetic names only; the
image is never run. SHA-256:

| File | SHA-256 |
|---|---|
| `past.dll` | `62e18332df2e18693ec18c828c7955c6d0f185aeb9a89b1899b8bc1c768a1aa9` |
| `past.pdb` | `192bba648d2d25e6ffcc4313eb5d8cf53f06e3dc981280d05062a7b7ecfa237b` |

Calls that hand on more registers than the callee's prototype lists: what a `switch` left in them, a value
the caller sets for the call, and a callee the linker folded with one of another prototype. Read by the
test `registers_left_over_from_other_work_are_no_arguments`.
