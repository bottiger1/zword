# width_compares

Synthetic names only. `widths.cpp`, built by `build.sh`, without symbols.

- `widths_o0.so` (sha256 `f96897cc72c454143a343bd5500eaaf618028588b1ff73146852ac08ee5421b6`): g++-13 `-O0`. The limits
  are `register` variables, which an unoptimised build compares with as they are.
- `widths_o2.so` (sha256 `f44f6053ea3691ac3df962d190616966bd6a1cf289f20d5c8d40bc67026a8e73`): g++-13 `-O2`, for the
  functions whose limit `HIDE` keeps from the optimizer.
- `widths_o2.dll` (sha256 `84e468d7b2e7cc963c0fe95ec7f8bb89c6e7d19a5fd3bec645cdfc71c736a30c`): MSVC 14.50 (cl.exe
  19.50.35741, x64) under Wine, `/O2 /d2SSAOptimizer-`. Without its SSA optimizer cl.exe leaves these comparisons in the
  code, as releases before it did.

`over_64`, `divided`, `over_32`, `below_zero`, `every_byte` and `never_equal` compare with a number that the width of the
operand decides: no text shows the comparison or the branch nothing takes. (g++ calls `too_many` in `divided`.)
`almost_64`, `below_signed` and `sign_extended` are one step beside such a number, and `only_reader`, `only_divided` and
the first load of `read_again` are accesses only the comparison makes: they stay.
`selected`, `returned`, `quotient`, `masked` and `scaled` load or divide for a value the answer discards: the text keeps
the comparison or the access. In `one_of_two` the comparison of `size` goes, and that of `value` stays where it is needed.
`or_other` to `left_for_a_call` are read from `widths_o2.so`: the value the answer discards stays in the register it was
loaded into, which a return or a call may read as far as the machine code tells. Every load and division of the source
stands in the text.
