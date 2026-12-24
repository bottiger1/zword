# typed_void

`void.cpp` built by `build.sh`: `void.dll` with `void.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2`)
under Wine with msvc-wine, without the C runtime. Synthetic names only; the image is never run. SHA-256:

| File | SHA-256 |
|---|---|
| `void.dll` | `d347d6131bfbaad6c9f56349a737951988876c258aaec2415a0e0d92fd4dbac0` |
| `void.pdb` | `8265beb890f1d932bc5edaca687c4a1c46213a3c43ed3d3baf26d487cd75fbc0` |

Functions declared `void` whose code leaves something in RAX: the address of a global, or what the call they
end in returned; one of them is called as a function that returns a pointer. Read by the test
`a_function_declared_void_returns_nothing`.
