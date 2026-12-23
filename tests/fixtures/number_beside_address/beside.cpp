// Numbers of an instruction beside the address of its memory operand. The
// linker puts `cells` at 0xf000 in beside.so, so the elements read here lie
// just below 0x10000: near 0xffff, which is what zero-extending sixteen bits
// keeps. `levels` lies at LEVELS, and the numbers its elements are compared
// with equal the addresses of the elements.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define CELLS
#define LEVELS 0x13000
#else
#define API extern "C" __attribute__((noinline))
#define CELLS __attribute__((section(".cells")))
#define HIDDEN __attribute__((visibility("hidden")))
#define LEVELS 0xe000
#endif
#ifdef _MSC_VER
int levels[64] = {1, 2, 3};
unsigned short cells[0x800] = {4, 5};
#else
HIDDEN __attribute__((section(".levels"))) int levels[64] = {1, 2, 3};
HIDDEN CELLS unsigned short cells[0x800] = {4, 5};
#endif

API unsigned widened() { return cells[0x7e0]; }
API unsigned joined(unsigned a) { return cells[0x7ff] | a; }
API unsigned added(unsigned a) { return cells[0x7f3] + a; }
API int above(unsigned a) { return a > cells[0x7f0]; }
API int same(unsigned short a) { return cells[0x7f8] == a; }
API void kept(unsigned short a) { cells[0x7e8] |= a; }

API int level_at() { return levels[4] == LEVELS + 0x10; }
API int level_past() { return levels[4] > LEVELS + 0x14; }
API int level_bits() { return (levels[5] & (LEVELS + 0x14)) != 0; }
