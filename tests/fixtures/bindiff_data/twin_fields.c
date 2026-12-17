/* Two pairs of functions of the same code that write other fields of
 * one struct, which the compiler splits into globals of their own, and a
 * caller that picks one of each pair through a table. Build 1 calls the
 * b writers, build 2 the c writers, and the initial values let only the
 * b writers of build 1 and the c writers of build 2 read the same: their
 * pairs, which only the callers choose, are the only ones that say b
 * became c. */
#define KEEP __attribute__((noinline, used))
#if EDIT == 1
static struct { long a, b, c; } fields = {1, 0, 5};
#define K 0
#else
static struct { long a, b, c; } fields = {1, 7, 0};
#define K 1
#endif
KEEP void wb_set(long v) { fields.b = v; }
KEEP void wc_set(long v) { fields.c = v; }
KEEP long wb_add(long v) { fields.b += v; return fields.b; }
KEEP long wc_add(long v) { fields.c += v; return fields.c; }
static void (*const set[2])(long) = {wb_set, wc_set};
static long (*const add[2])(long) = {wb_add, wc_add};
KEEP long f_sel(long v) { set[(v & 0) + K](v); return add[(v & 0) + K](v) + 505; }
KEEP long c_top(long v) { return f_sel(v) * 3 + 606; }
void _start(void) { c_top(1); for (;;) {} }
