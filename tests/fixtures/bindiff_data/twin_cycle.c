/* twin_cycle.c: twins in a call cycle. top calls fa (EDIT=1) or fb
   (EDIT=2); fa calls w_one, fb calls w_two; w_one calls fa back and w_two
   calls fb back. fa/fb and w_one/w_two are twins (the same code with
   other targets). */
#define KEEP __attribute__((noinline, used))
struct { long a, b, c; } fields; /* not static: the stores stay */
KEEP long fa(long v);
KEEP long fb(long v);
KEEP long w_one(long v) { fields.b = v; return v > 3 ? fa(v - 1) : v; }
KEEP long w_two(long v) { fields.c = v; return v > 3 ? fb(v - 1) : v; }
KEEP long fa(long v) { return w_one(v) + 505; }
KEEP long fb(long v) { return w_two(v) + 505; }
#if EDIT == 1
KEEP long top(long v) { return fa(v) * 3 + 606; }
#else
KEEP long top(long v) { return fb(v) * 3 + 606; }
#endif
KEEP long up(long v) { return top(v) + 707; }
void _start(void) { up(1); fa(2); fb(3); for (;;) {} }
