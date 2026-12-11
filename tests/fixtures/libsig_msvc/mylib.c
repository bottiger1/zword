/* a small static library (the "library" a set is built from). */
static int counter;                 /* zero fill (.bss) */
static int seed = 7;                /* initialised writable data */
static const int table[4] = {11, 22, 33, 44};
__declspec(noinline) int lib_next(void) { return ++counter * 3; }
__declspec(noinline) int lib_seed(void) { seed = seed * 1103515245 + 12345; return (seed >> 8) & 0x7fff; }
__declspec(noinline) int lib_tab(int i) { return table[i & 3] * 5; }
__declspec(noinline) int lib_helper(int x) { return x * 9 + counter; }
__declspec(noinline) int lib_wrap(int x) { return lib_helper(x) + 1; }
