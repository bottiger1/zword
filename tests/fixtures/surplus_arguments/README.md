# surplus_arguments

Synthetic names only. `surplus.cpp`, built by `build.sh`.

- `surplus.dll` (sha256 `44d9f59a055e52baea5e2079a88f12f45cf8516c4dde1b5d1a91dadcd42ec592`): MSVC 14.50 (cl.exe
  19.50.35741, x64) under Wine, `/O2`, no PDB.
- `surplus.so` (sha256 `5cd0c08bc7f69c028d1cec93f5be7e2c4729e629be0a4554aa3c95fcb22395c1`): g++-13 `-O2`,
  `-maccumulate-outgoing-args`, stripped.

`tell` and `tell_part` call a variadic function whose format string has one conversion while the register of the next
argument still holds the 0x11 of an earlier call; `tell_two` and `tell_wide` pass a number they also store. In `release`
cl.exe loads the table of the object into the register of the next argument to call through it, in `shown` it copies the
table there because the source passes it. `many` compares the high half of a product that `product` passes. `straight` has
64 calls with stack arguments in a row, more code than a block of the graph holds.
