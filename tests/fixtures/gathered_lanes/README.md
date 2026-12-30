# gathered_lanes

`lanes.cpp` built by `build.sh`: `lanes.dll` by MSVC 14.50 (cl.exe 19.50.35741, x64, `/O2`) under
Wine with msvc-wine, without the C runtime, and `lanes.so` by g++ 13.3.0 (`-O2`, stripped).
`pair.cpp` by the same g++ with its DWARF is `pair.so`. `named.cpp` is built both ways: `named.dll`,
and `named.so` with its DWARF. `masks.cpp` by g++ with its DWARF is `masks.so`.
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `lanes.dll` | `3429f3dbfe6febfef8a052d0b4ee3f270bba3636d6a40574e2f0d55a8004a0c7` |
| `lanes.so` | `24578a1308fb0f523012f7c72d240f51cc05ba702e12fb0902a5fe1f4a833305` |
| `pair.so` | `687ab058439912b39cda1ddc376e897fe66d1cb6eb9bdac38d43f37e2f769c72` |
| `named.dll` | `ac0f36e6258e32ac2b6dcfd3e6c7ce4ed8a579d8f382f240888e166646ab9c12` |
| `named.so` | `f7e02000224887c5779c0d18afa00dfde836775592840823e6f64c889b800532` |
| `masks.so` | `d6503858d5e12ce92c256a97bee0428abd5e1d68ca4e78656de332e15cde958c` |

Vectors put together from single numbers, 64-bit pairs, other vectors and zeros, the forms compilers
write with UNPCKLPS, MOVLHPS, MOVQ, PUNPCKLQDQ, SHUFPS and MOVSS. Read by the test
`gathered_lanes_print_as_the_vector_they_make`. `pair.so` stores its floats as one
vector in functions that return nothing, read by `a_vector_a_void_function_leaves_is_no_result`. `named.cpp`
has vectors whose lanes are named more than once, read by
`a_vector_named_lane_by_lane_is_given_a_value`, and `double` parameters moved into the high half of
one, read by `a_double_moved_into_the_high_half_stays_a_double`. `masks.so` returns the
low lane of a comparison mask, read by `bits_left_in_eax_are_no_float_result`.
