/* twin_chain.c: 12 levels of twins. a_i calls a_{i+1} and b_i calls
   b_{i+1}; a_12 writes s.b and b_12 writes s.c. top calls a_1 (EDIT=1) or
   b_1 (EDIT=2). Each level pairs only by its structure. */
#define KEEP __attribute__((noinline, used))
struct { long a, b, c; } s;
KEEP long a_1(long v);
KEEP long a_2(long v);
KEEP long a_3(long v);
KEEP long a_4(long v);
KEEP long a_5(long v);
KEEP long a_6(long v);
KEEP long a_7(long v);
KEEP long a_8(long v);
KEEP long a_9(long v);
KEEP long a_10(long v);
KEEP long a_11(long v);
KEEP long a_12(long v);
KEEP long b_1(long v);
KEEP long b_2(long v);
KEEP long b_3(long v);
KEEP long b_4(long v);
KEEP long b_5(long v);
KEEP long b_6(long v);
KEEP long b_7(long v);
KEEP long b_8(long v);
KEEP long b_9(long v);
KEEP long b_10(long v);
KEEP long b_11(long v);
KEEP long b_12(long v);
KEEP long a_12(long v) { s.b = v; return v; }
KEEP long b_12(long v) { s.c = v; return v; }
KEEP long a_1(long v) { return a_2(v + 1) * 3; }
KEEP long a_2(long v) { return a_3(v + 1) * 3; }
KEEP long a_3(long v) { return a_4(v + 1) * 3; }
KEEP long a_4(long v) { return a_5(v + 1) * 3; }
KEEP long a_5(long v) { return a_6(v + 1) * 3; }
KEEP long a_6(long v) { return a_7(v + 1) * 3; }
KEEP long a_7(long v) { return a_8(v + 1) * 3; }
KEEP long a_8(long v) { return a_9(v + 1) * 3; }
KEEP long a_9(long v) { return a_10(v + 1) * 3; }
KEEP long a_10(long v) { return a_11(v + 1) * 3; }
KEEP long a_11(long v) { return a_12(v + 1) * 3; }
KEEP long b_1(long v) { return b_2(v + 1) * 3; }
KEEP long b_2(long v) { return b_3(v + 1) * 3; }
KEEP long b_3(long v) { return b_4(v + 1) * 3; }
KEEP long b_4(long v) { return b_5(v + 1) * 3; }
KEEP long b_5(long v) { return b_6(v + 1) * 3; }
KEEP long b_6(long v) { return b_7(v + 1) * 3; }
KEEP long b_7(long v) { return b_8(v + 1) * 3; }
KEEP long b_8(long v) { return b_9(v + 1) * 3; }
KEEP long b_9(long v) { return b_10(v + 1) * 3; }
KEEP long b_10(long v) { return b_11(v + 1) * 3; }
KEEP long b_11(long v) { return b_12(v + 1) * 3; }
#if EDIT == 1
KEEP long top(long v) { return a_1(v) + 505; }
#else
KEEP long top(long v) { return b_1(v) + 505; }
#endif
void _start(void) { top(1); a_1(2); b_1(3); for (;;) {} }
