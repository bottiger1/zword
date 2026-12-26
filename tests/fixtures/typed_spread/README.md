# typed_spread

`spread.cpp` built by `build.sh`: `spread.dll` with `spread.pdb` by MSVC 14.50 (cl.exe 19.50.35741, x64,
`/O1`) under Wine with msvc-wine, without the C runtime, and `spread.so` by g++ 13.3.0 (`-O2`) with its
DWARF. Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `spread.dll` | `1d6662f5f212da80782dbb33f01cf53701d0b1692d1dd6f4e32b711bd82fb58c` |
| `spread.pdb` | `52b8981eda62a471a92e6a194c24405448815d0f570b74681b05dadafc7fb928` |
| `spread.so` | `75a3c64296d027c7b25bde93ae9c6adc05bb2df91a008d637925716c52f51269` |

Numbers handed to a function of variable arguments, which Microsoft's convention copies into the integer
register, beside whole registers and integers. Read by the test `a_number_for_variable_arguments_is_no_register`.
