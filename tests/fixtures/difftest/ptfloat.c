/* Parameters typed by debug information as float, double or bool: a float
   or double parameter is its XMM register, read as its value or as its
   bits as the code reads it, and its unoptimized spill slot keeps its own
   name; a bool parameter is the low byte of its register. */
/* t1-raw */
#include "t1corpus.h"

/* t1-types */
struct q4 { int32_t a; float f; };
/* t1-types-end */

T1_NOINLINE T1 uint64_t pf_fbits(float f) { uint32_t b; __builtin_memcpy(&b, &f, 4); return b >> 23; }
T1_NOINLINE T1 uint64_t pf_dbits(double d) { uint64_t b; __builtin_memcpy(&b, &d, 8); return b ^ 1; }
T1_NOINLINE T1 int64_t pf_fcmp(float f, int64_t k) { return f < (float)k; }
T1_NOINLINE T1 int64_t pf_dmix(int64_t a, double d, double e) { return a + (int64_t)(d * e); }
T1_NOINLINE T1 int64_t pf_bool(_Bool b, int64_t v) { return b ? v : -v; }
