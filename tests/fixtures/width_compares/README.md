# width_compares

Synthetic names only. `widths.cpp`, built by `build.sh`, without symbols.

- `widths_o0.so` (sha256 `d1fd83c638fa3037d1d22209639f7a4d0ef8992ff94979613ea9893357f0994e`): g++-13 `-O0`. The limits
  are `register` variables, which an unoptimised build compares with as they are.
- `widths_o2.dll` (sha256 `ad7888c796f311a7a3fa9693fb0cfd0080904b60b3f188b8493928c15972f075`): MSVC 14.50 (cl.exe
  19.50.35741, x64) under Wine, `/O2 /d2SSAOptimizer-`. Without its SSA optimizer cl.exe leaves these comparisons in the
  code, as releases before it did.

`over_64`, `divided`, `over_32`, `below_zero`, `every_byte` and `never_equal` compare with a number that the width of the
operand decides: no text shows the comparison or the branch nothing takes. (g++ calls `too_many` in `divided`.)
`almost_64`, `below_signed` and `sign_extended` are one step beside such a number, and `only_reader`, `only_divided` and
the first load of `read_again` are accesses only the comparison makes: they stay.
