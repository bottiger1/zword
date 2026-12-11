# libsig_msvc

Library state and inexact matches (`tests/libsig.rs`), built by `build.sh`
with cl 19.50 `/O2 /GS-`: the static libraries `mylib.c`, `mylib2.c` and
`mylib3.c`, and the programs `prog.c`, `prog2.c` and `prog3.c` linking them.
Never run.

What the tests expect of a set built from each library and applied to its
program:
- `prog.exe` holds `lib_seed` and `my_seed`, the same code on its own
  initialised state; `prog2.exe` holds `lib_count` and `my_count`, the same
  code on its own zero-filled state. Each library object is one place, and
  the two copies need it at two addresses: neither is exact. `my_mix`, a byte
  copy of the pure `lib_mix`, is exact under the library name, and so is
  `my_wrap2`, which calls it.
- `prog3.exe`: `lib_rnd` calls `rand`, which no applied set names: it is
  inexact.

SHA-256: `prog.exe`
`3e97a8ecbc63d49fb7d0f8363c0fc4ceaf904563b837f6da427d08c831f602b0`,
`prog2.exe` `7e4423dd448e5bbd93d420cd9260b7a6b8d28d1f7a6d1d1dede489f2a034a3b5`,
`prog3.exe` `6f7dbda069444883a64799e8ac2d1e21b43d2cb0748a7ff1973913cf49766127`,
`mylib.lib` `8d6fdf9e0ed94366aa14ce78cfb4fbee7e996b322963d75d2118114f4d45ffc9`,
`mylib2.lib` `4941f68bfcbe054c34aa5739e42df8fe2561143317462cdf2f52cfc416b4ef56`,
`mylib3.lib` `de69585bce3a739a2f0162e34af3b89e0c1efb33f9007ad0ef77b45ee96f43dc`.
