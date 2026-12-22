# widths

`widths.so` (x86-64 ELF, gcc 13.3.0 `-O2`, stripped of its local symbols)
and `widths.dll` (x86-64 PE, MSVC `/O2`) are built by `build.sh` from
`widths.c`. Neither is ever run. SHA-256
`b28d8d63ce76f3727f994293266cc6dc6a910416948a097541ef52913e259fc7`
(`widths.so`) and
`5ed657c4bfd20e5b3516c48f4c03c807818b5a4f89328a5998d83e3067523967`
(`widths.dll`).

| Function | Code |
|---|---|
| `carry` | a 64-bit sum of a 32-bit load and a constant that is `r` on one path |
| `below` | `strtol`'s result compared as an unsigned number |
| `bytes` | `wcschr`'s result moved by the bytes of two characters |
