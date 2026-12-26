# typed_constness

`constness.cpp` built by `build.sh`: `constness.dll` with `constness.pdb` by MSVC 14.50 (cl.exe, x64, `/O2`)
under Wine with msvc-wine, without the C runtime, and `constness.so` by g++ 13 (`-O2`, DWARF).
Synthetic names only; neither is ever run. SHA-256:

| File | SHA-256 |
|---|---|
| `constness.dll` | `b779b22a9096d3498f977dacc1716fb651949ed1fa922ab12a200fc7d6e6f13a` |
| `constness.pdb` | `b38fef1e0275098b356bc0fc13d4dfe823f0b6ec51c3c20400081fb37c91b15e` |
| `constness.so` | `54d673507944c0ff7adab716ca0d702e23f2ebef9e607ca2271ce4155c595e80` |

A function for a `const T &` beside one for a `T &`: which one C++ calls depends on whether the
object is `const` (`a0` on). Also `T &&`, two types of one name, typedefs, and objects of a derived
class returned as a reference to their base (`d0` on).
Read by the test `an_object_is_given_to_a_reference_as_const_as_it_is`.
