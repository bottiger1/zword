# extra_argument

`extra.so` (x86-64 ELF, no libraries) is built by `build.sh` from `caller.c`
and `callee.c` with gcc 11.4.0 (`-O2`, stripped). It is never run. The caller
is compiled against an old declaration of `scale` with two parameters: it sets
a second argument register, which the one-parameter definition never reads.
SHA-256 of `extra.so`:
`d530da85d6e164392df5c48eda52ac3ae45d6a88f065a63cde38e60243493560`.

| Function | Address |
|---|---|
| `area` | 0x1000 |
| `side` | 0x1020 |
| `scale` | 0x1040 |
