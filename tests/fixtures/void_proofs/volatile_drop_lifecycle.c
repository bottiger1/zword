// Static constructors the loader calls from .init_array, nothing else.
// a_vload's only instruction besides the frame is a volatile read whose
// value nothing uses; a_load stores, then reads back through a volatile
// pointer. The reads are memory accesses the code makes.
__attribute__((visibility("hidden"))) volatile long g_total;
__attribute__((visibility("hidden"))) long plainv;
__attribute__((visibility("hidden"), noinline)) long note(long v) { g_total = g_total + v; return g_total; }
__attribute__((constructor, noinline)) static long a_call(void) { long r = note(1); g_total = 0; return r; }
__attribute__((constructor, noinline)) static long a_vload(void) { return g_total; }
__attribute__((constructor, noinline)) static long a_load(void) { plainv = 3; return *(volatile long *)&plainv; }
