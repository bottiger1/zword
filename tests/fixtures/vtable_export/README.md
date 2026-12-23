# vtable_export

`ends.so` (x86-64 ELF: g++ 13.3, `-O2 -fPIC -ffunction-sections
-fdata-sections`, hidden visibility, gold, local symbols left out with
`-x`) is built by `build.sh` from `ends.cpp`. SHA-256
`c7b00fb76155a9403914114e296a02921fbea9ded771b6328688d0540d86c286`.

- `Here` derives from `Both` of another library and inherits its overriders
  of the second base: the first two entries of `Here`'s second table are
  `_ZThn16_...` thunks that the loader binds by name.
- The static array `steps`, two function addresses without a symbol,
  follows `U`'s vtable, and code refers only to its second entry. Only the
  size of `_ZTV1U` (32 bytes: two header words, two functions) says that
  the word after `U::u2` is none of `U`'s slots.
