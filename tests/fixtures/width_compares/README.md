# width_compares

Synthetic names only. `widths.cpp`, built by `build.sh`, without symbols.

- `widths_o0.so` (sha256 `02e7dbdb83a791afda41e8c1e1ac06ee70d4a955c1247428a32069515cc6118b`): g++-13 `-O0`. The limits
  are `register` variables, which an unoptimised build compares with as they are.
- `widths_o2.dll` (sha256 `f524e9f4274da4c5bc7e8e465d08f64b2ff1fe768c16f254cf5071c08a2f409e`): MSVC 14.50 (cl.exe
  19.50.35741, x64) under Wine, `/O2 /d2SSAOptimizer-`. Without its SSA optimizer cl.exe leaves these comparisons in the
  code, as releases before it did.

`over_64`, `divided`, `over_32`, `below_zero`, `every_byte` and `never_equal` compare with a number that the width of the
operand decides: no text shows the comparison or the branch nothing takes. (g++ calls `too_many` in `divided`.)
`almost_64`, `below_signed` and `sign_extended` are one step beside such a number, and `only_reader`, `only_divided` and
the first load of `read_again` are accesses only the comparison makes: they stay.
`selected`, `returned`, `quotient`, `masked` and `scaled` load or divide for a value the answer discards: the text keeps
the comparison or the access. In `one_of_two` the comparison of `size` goes, and that of `value` stays where it is needed.
