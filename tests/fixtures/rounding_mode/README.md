# rounding_mode

`rounding.so` (x86-64 ELF, GCC 13.3.0, with DWARF) and `rounding.dll` with
`rounding.pdb` (x86-64 PE, MSVC 14.50 with `/fp:strict`, under which it moves
no conversion over a call) are built by `build.sh` from `rounding.c`.
None is ever run. SHA-256:

- `rounding.so` `5a0eeaf89dd697d3dafd2af55341c0890fef95a805fb2ac781b6977e771d8d77`
- `rounding.dll` `2736ede0d8cb013b20e8598708cec51a8499d3bfece0412cf0d227f71e3c67f0`
- `rounding.pdb` `098e5b324051a58c63938c1e1ee606888d31958655c4f58f640094cf37cea4ce`

`set_mode` writes MXCSR, as `fesetround` does. `round_then_set`, `round_maybe`,
`round_load` and `round_inline` convert before the mode changes, `round_up`
between two changes, `round_twice` before and after one (GCC, which takes the
two for equal, converts once). The other functions take a `float` or a
`double` in an XMM register and read it with CVTSS2SI, CVTSD2SI, CVTTSS2SI,
ADDSS, SHUFPS, UNPCKLPD or a packed shift.
