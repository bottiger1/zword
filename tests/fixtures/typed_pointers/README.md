# typed_pointers

`pointers.cpp` built by `build.sh`: `pointers.dll` with `pointers.pdb` by MSVC 14.50 (cl.exe
19.50.35741, x64, `/O2`) under Wine with msvc-wine, without the C runtime, and `pointers.so` by g++
13.3.0 (`-O2`) with its DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `pointers.dll` | `0e10c91896ecbf7295961eb051d251585f3714516e68d0fc81df4ecbf7a1262d` |
| `pointers.pdb` | `c08b2e5cb0b9095744884dc6aed0d19a106b05a1e15ef74ec29474f2942bd922` |
| `pointers.so` | `07ea3086eaf98f2a1feb496079cf07af008dfa3058a80068c73e7701c67f6339` |

Calls through pointers to functions whose type the debug information gives: a parameter, a global, a
member of a table behind a global, and a local copy. In `either` a union does not say which of two
types it is, and `no_pointer` calls an integer. Read by
`a_call_through_a_typed_pointer_passes_what_its_type_lists` in `tests/types.rs`.
