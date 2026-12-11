/* a function whose callee (the CRT's rand) no applied set names: tentative. */
#include <stdlib.h>
__declspec(noinline) int lib_rnd(int x) { int r = rand(); return (r * 0x45d9f3b) ^ (x >> 3) ^ (x + r * 0x119de1f3); }
