/* A static callee the assembler calls without a relocation. */
int ext_a(int x);
static __attribute__((noinline)) int helper(int x) { return ext_a(x) * 7 + (x ^ 0x77); }
__attribute__((noinline)) int lib_entry(int x) { return helper(x) + helper(x + 1) * 3; }
