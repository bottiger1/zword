# typed_pointers

`pointers.cpp` built by `build.sh`: `pointers.dll` with `pointers.pdb` by MSVC 14.50 (cl.exe
19.50.35741, x64, `/O2`) under Wine with msvc-wine, without the C runtime, and `pointers.so` by g++
13.3.0 (`-O2`) with its DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `pointers.dll` | `941c6f3b686f1ee9c740691f8ec8e6d1337e1c08958d570053daba34feeb7d83` |
| `pointers.pdb` | `b94cdf75d97249068c8be26c976e31cea8e4ce167c8dd4906b79b5e326a7f4df` |
| `pointers.so` | `3a34cccabbd335df5b9f7fe8d989b7b60af6c8218088faedc8078b63e25b4730` |

Calls through pointers to functions whose type the debug information gives: a parameter, a global, a
member of a table behind a global, and a local copy. In `either` a union does not say which of two
types it is, and `no_pointer` calls an integer. Read by
`a_call_through_a_typed_pointer_passes_what_its_type_lists` in `tests/types.rs`.
