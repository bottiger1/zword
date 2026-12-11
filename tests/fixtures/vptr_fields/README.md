# vptr_fields

`vptrs.so`, `vptrs-symbols.so` and `vptrs-nortti.so` (x86-64 ELF: g++
13.3, `-O2 -fPIC`, hidden visibility; stripped but for
`vptrs-symbols.so`, the same build as `vptrs.so`; the last with
`-fno-rtti`) and `vptrs.dll`
(x86-64 PE: MSVC cl 14.50, `/O2 /GR`) are built by `build.sh` from
`vptrs.cpp`. SHA-256: `vptrs.so`
`08ff643ab1e950319bd937067aafae59fbb02beab3546f156750059c4350714a`,
`vptrs-symbols.so`
`128ae7cbb2d2f9c0965e22c90641fc38f0c8a04b71696c633c35f279a35aa5e1`,
`vptrs-nortti.so`
`55d4d72aabb442fb3476a23bec662abdf3ec9072b62bfe0da439a945eb8d9c38`,
`vptrs.dll`
`fdbb2dd3f97f14076a5e0556c23cd384656819101c21d9c7a1cf0319dd3d8af7`.

| Class | Vtable pointers its tables place |
|---|---|
| `C : A, B` | 0 (with A) and B's offset (0x10) |
| `W : virtual V` | 0; V's is wherever a derived class puts V |
| `X : W` | 0; V's likewise |

`C::f` and `C::g` each read the vtable pointer of the other base. Without
RTTI the tables are found only from the code that stores them.

A table proves the vtable pointer in the ELF builds only inside its
class's `_ZTV` symbol: `vptrs-symbols.so` proves them; the stripped
`vptrs.so` proves them given the sizes `vptrs-vtables.nm` lists (its
`_ZTV` and `_ZTC` symbols, `nm -S` of `vptrs-symbols.so`), imported as
annotations. `vptrs.dll` proves them from its complete object locators.
