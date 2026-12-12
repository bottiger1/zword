// Names a lookup must tell apart: overloads of ov, a file-local helper
// that names_b.cpp also has, and calc, called by use_calc. EDIT_new
// changes ov(double), calc and use_calc. calc is hidden: a stripped build names
// it only through an imported symbol list.
#define KEEP __attribute__((noinline, visibility("default")))
#define HIDE __attribute__((noinline, visibility("hidden")))
static int helper(int x) { return x * 3 + 1; }
KEEP int ov(int x) { return x + 1; }
#ifdef EDIT_new
KEEP double ov(double x) { return x * 4.0; }
HIDE int calc(int x) { return x * 9 - 2; }
#else
KEEP double ov(double x) { return x * 2.0; }
HIDE int calc(int x) { return x * 7 - 2; }
#endif
KEEP int use_a(int x) { return helper(x) + 2; }
#ifdef EDIT_new
extern "C" KEEP int use_calc(int x) { return calc(x) + calc(x + 2); }
#else
extern "C" KEEP int use_calc(int x) { return calc(x) + calc(x + 1); }
#endif
