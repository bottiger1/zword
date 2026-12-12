// Callees that change to another function printed alike: both calls
// moves_b.cpp's file-local helper in the base build and this unit's in the
// new one, and f calls ov(int) in the base build and ov(long) in the new
// one. ov is hidden: a stripped build names it only through an imported
// symbol list.
#define KEEP __attribute__((noinline, visibility("default")))
#define HIDE __attribute__((noinline, visibility("hidden")))
static __attribute__((noinline)) int helper(int x) { return x * 3 + 1; }
KEEP int use1(int x) { return helper(x) + 10; }
#ifdef EDIT_new
extern "C" KEEP int both(int x) { return helper(x) + 30; }
#endif
HIDE int ov(int x) { return x * 3 + 5; }
HIDE int ov(long x) { return (int)(x * 5 - 2); }
#ifdef EDIT_new
extern "C" KEEP int f(int x) { return ov((long)x) + 30; }
#else
extern "C" KEEP int f(int x) { return ov(x) + 30; }
#endif
extern "C" KEEP int g(int x) { return ov(x) + ov((long)x); }
