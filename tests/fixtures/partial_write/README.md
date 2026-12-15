# partial_write

`part.dll` is `part.c` built by `build.sh` with the clang of zig 0.17.1
(`zig cc -target x86_64-windows-gnu -O2 -shared`); sha256
`e0d2aa1357eeda528033dcf8cc23c079008ae2d6dd297b3eb7ec7a82c83f062e`.

- `i_dec16` writes `mov ax, 0xffff` and then `lock xadd [rcx], ax`: only AX
  is read again, so no bit of the caller's RAX reaches the result.
- `x_16` passes its second argument, in DX, to `xchg`: the parameter stays.
