# short_strings

`strings.cpp` (with debug information) and `plain.cpp` (without), and `ends.cpp` (with), built by `build.sh` with MSVC
14.50 (cl.exe 19.50.35741, x64) under Wine with msvc-wine, without the C runtime, at `/O1` and
`/O2`. Synthetic names only; never run. SHA-256:

| File | SHA-256 |
|---|---|
| `strings_o1.dll` | `a1988ca3b0946a9fbaeda429d3443147f14d06d86406102ecf5c1c98866ddb26` |
| `strings_o2.dll` | `04551a4df08705f5881819b87ee0e67e75269e1a9236fc6c6236e804a5e5b7c1` |
| `strings_o1.pdb` | `ca3a73bb41b97425bf8cba76371bf3a7432a6fa906344bfcb46ec4e4394bacb2` |
| `strings_o2.pdb` | `09c08bf2cc0b0d2519e19622b96f59b46656f1d4a9316a83995b19dec511c093` |
| `ends_o1.dll` | `6a40262f895f1031e7bd3e4c44d739b1d056e585e3f1fc3a2b7d7382d6d3b6e5` |
| `ends_o2.dll` | `2adb1ba85671651571c33221c5c4a1cdfb5aae1719386263bd685bdfa47bcc18` |
| `ends_o1.pdb` | `9e913b557fc690df846856166a966e199f63ef3b4a3282c40104940a2845a9ea` |
| `ends_o2.pdb` | `cf8487b83f151a7b32bd3d558690b6387b917eb5375f8788ae62677e9da1748c` |

String literals of one character or none given to `char *` parameters or in place of a null
pointer; and what has the address of one without being meant as it: the end of an array or of
another literal, a compared address, numbers, wide characters.
