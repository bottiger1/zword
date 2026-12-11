/* A double left in XMM0 across a local void callee GCC's -fipa-ra knows
   keeps it: the function's result, with nothing in RAX. */
#include <stdlib.h>
#define EXPORT __attribute__((visibility("default")))
#define NOINLINE __attribute__((noinline))
static int counter;
static NOINLINE void bump(const char *p) { counter += p[0]; }
static NOINLINE void tick(void) { counter++; }
/* strtod's double kept across bump. */
EXPORT double k_strtod(const char *s) { double r = strtod(s, 0); bump(s); return r; }
/* the void twin: strtod's result dropped. */
EXPORT void k_strtod_v(const char *s) { (void)strtod(s, 0); bump(s); }
/* the entry double kept across tick. */
EXPORT double k_entry(double x) { tick(); return x; }
EXPORT void k_entry_v(void) { tick(); }
/* a computed double kept across tick. */
EXPORT double k_comp(double x) { double r = x * 3.0; tick(); return r; }
EXPORT int get(void) { return counter; }
