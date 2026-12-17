/* A caller that switches between two functions of the same code: w_one
 * and w_two write other fields of one struct, which the compiler splits
 * into globals of their own. f_sel reaches w_one through a table (EDIT=1)
 * or w_two (EDIT=2); at -O2 the call is direct. r_all reads every field
 * and nothing else has its code; c_all calls it and is the same in both. */
#define KEEP __attribute__((noinline, used))
static struct { long a, b, c; } fields;
KEEP void w_one(long v) { fields.b = v; }
KEEP void w_two(long v) { fields.c = v; }
static void (*const table[2])(long) = {w_one, w_two};
#if EDIT == 1
KEEP long f_sel(long v) { table[v & 0](v); return 505; }
#else
KEEP long f_sel(long v) { table[(v & 0) + 1](v); return 505; }
#endif
KEEP long r_all(void) { return fields.a + fields.b * 3 + fields.c * 7; }
KEEP long c_all(void) { return r_all() + 606; }
void _start(void) { f_sel(1); c_all(); for (;;) {} }
