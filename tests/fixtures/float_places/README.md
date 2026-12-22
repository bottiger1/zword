# float_places

Scalar floating point kept in struct fields, a global, locals, a home slot
and over a loop, beside values that are not floats, for `tests/onecall.rs`.
Built by `build.sh` from `places.c`; no runtime libraries, no debug
information. None of the images is ever run.

| File | Compiler | SHA-256 |
|---|---|---|
| `places.dll` | MSVC 19.50 `/O2` | `0d0f430b8c405915461494b597edccc421347de0025fd6cd9c14389d057277da` |
| `fast.dll` | MSVC 19.50 `/O2 /fp:fast` | `3eb639be27ac5b9c69a070a7d10d01635453b7b40193c26fbb106e393b94b4de` |
| `places.so` | gcc 13 `-O2` | `f9e35c14e4464011009613d5863747eb46499fb4f512d146bc89ded0365a9e94` |
| `fast.so` | gcc 13 `-O2 -ffast-math` | `72a1a42354dc790bd45f5f003b9da31c0e2740f6a7d5ec1a5fde0ba88edd5303` |

| Function | Code |
|---|---|
| `thrust` | loads, MULSS, ADDSS and a store of fields of one struct |
| `flip` | XORPS and ANDPS of a MOVSS or MOVSD load with a mask in read-only data |
| `adopt` | a field doubled, and an integer field that is only copied |
| `mixed_bits` | a float's bits multiplied as an integer; MSVC reads them back from the home slot it stored the float to |
| `steps` | two floats that change places on each trip of a loop, one of them after an addition |
| `trade` | two floats that change places with nothing computed |
| `lower` | MINSS: the second operand where the compare is false or unordered |
| `scale_low` | MULSS over a vector whose upper lanes are returned; MSVC only, gcc's code is also that of a `float` function |
| `amplify` | a writable global with an initial value |
| `across` | a float live over a call, in XMM6 (MSVC) or a stack slot (gcc) |
| `turned` | XORPS of a MOVSS load with a sign mask that MOVSS loads (MSVC); gcc makes it a 16-byte constant |
| `turn_pair` | two floats loaded, negated and stored as one 64-bit lane, whose low half is compared too (gcc); one after the other (MSVC) |
