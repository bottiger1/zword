/* Two places with equal bytes (gs.b == gs.c, garr[2] == garr[3]). EDIT_next
   makes f_fld, f_idx and f_w2 use the next field or element; g_fld and g_idx
   use the first in both builds, so a linker that folds identical functions
   gives the old f_fld and g_fld (f_idx and g_idx) one body. */
#ifdef _MSC_VER
#define KEEP __declspec(dllexport) __declspec(noinline)
#define HIDE
#else
#define KEEP __attribute__((noinline, visibility("default")))
#define HIDE __attribute__((visibility("hidden")))
#endif
#ifdef EDIT_next
#define F c
#define I 3
#else
#define F b
#define I 2
#endif
struct S { int a, b, c, d; };
HIDE struct S gs = {1, 2, 2, 4};
HIDE int garr[8] = {10, 11, 12, 12, 14, 15, 16, 17};
KEEP int f_fld(void) { return gs.F; }
KEEP int f_idx(void) { return garr[I]; }
KEEP void f_w2(int v) { garr[I] = v; }
KEEP int g_fld(void) { return gs.b; }
KEEP int g_idx(void) { return garr[2]; }
