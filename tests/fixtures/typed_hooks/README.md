# typed_hooks

`hooks.cpp` built by `build.sh`: `hooks.dll` with `hooks.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O2`) under Wine with msvc-wine, without the C runtime, and `hooks.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `hooks.dll` | `e4641e6a9fabcefdc1e5339736571e905ff639d649830a565df25905fb4750f2` |
| `hooks.pdb` | `ebacefd600d92a4a04aac41e3c51ba7b2ac934f9f42c037bebdd9f7294350f6f` |
| `hooks.so` | `626eda3bac9a10673775fd6e4a6b4c748e5c7a85f17fb0068e2e3bbad34c2bd2` |

Tables of virtual functions that a call or a store may write after they were read, indices of which the
code does not say what array they are of, and an index the code uses as a pointer. Read by the tests in
`tests/types.rs` whose scratch folders are called `types-hooks`.
