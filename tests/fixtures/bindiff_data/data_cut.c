/* data_cut.c: objects with a number of their own that lead to another object
   far behind them. EDIT 2 changes the number of the objects code names, of
   the one behind `top` and of one of a ring; EDIT 3 that of the far object;
   EDIT 4 leaves out a pointer, so that one object less is read before the
   far one. Each object is linked behind those that point to it. */
#define N __attribute__((noinline))
#ifdef _MSC_VER
#define SHOWN __declspec(dllexport) __declspec(noinline)
#define HIDDEN
#else
#define SHOWN N
#define HIDDEN __attribute__((visibility("hidden")))
#endif
typedef long long L;
struct far { L first, second; const struct far *self; };
struct own { L number; const struct far *far; };
struct top { const struct own *behind; };
struct ring { L number; const struct ring *next; const struct far *far; };
struct skip { const L *extra; L number; };
extern HIDDEN const struct own own, same, behind;
extern HIDDEN const struct top top;
extern HIDDEN const struct ring ring_1, ring_2;
extern HIDDEN const struct skip skip;
extern HIDDEN const L extra[4];
extern HIDDEN const struct far far_1;
const L extra[4] = { 1, 2, 3, 4 };
const struct skip skip = { EDIT == 4 ? 0 : extra, 3 };
const struct own own = { EDIT == 2 ? 77 : 6, &far_1 };
const struct own same = { 9, &far_1 };
const struct top top = { &behind };
const struct ring ring_1 = { 1, &ring_2, &far_1 };
const struct own behind = { EDIT == 2 ? 78 : 7, &far_1 };
const struct ring ring_2 = { EDIT == 2 ? 79 : 2, &ring_1, 0 };
const struct far far_1 = { 5, EDIT == 3 ? 80 : 8, &far_1 };
SHOWN const void *u_own(void) { return &own; }
SHOWN L u_index(int i) { return (&own)[i].number + 1; }
SHOWN const void *u_same(void) { return &same; }
SHOWN const void *u_behind(void) { return &top; }
SHOWN const void *u_ring(void) { return &ring_1; }
SHOWN const void *u_skip(void) { return &skip; }
