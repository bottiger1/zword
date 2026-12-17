/* zero_api.so: a shared library with .text at 0; the exported api_mix is
 * at 0 and listed in both .symtab and .dynsym. */
__attribute__((visibility("default"), noinline)) int api_mix(int x) { return x * 9; }
