/* A table of this object's static functions. */
static __declspec(noinline) int helper(int x) { return (x * 37) ^ (x >> 2) ^ 0x1234; }
static __declspec(noinline) int helper2(int x) { return (x * 11) - (x >> 3) + 0x777; }
static int (*const ops[2])(int) = {helper, helper2};
__declspec(noinline) int lib_apply(int i, int x) { return ops[i & 1](x) * 5 + ops[(i + 1) & 1](x + 1); }
