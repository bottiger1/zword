// The other unit's file-local helper of the same name (see moves_a.cpp).
#define KEEP __attribute__((noinline, visibility("default")))
static __attribute__((noinline)) int helper(int x) { return x * 5 - 2; }
KEEP int use2(int x) { return helper(x) + 20; }
#ifndef EDIT_new
extern "C" KEEP int both(int x) { return helper(x) + 30; }
#endif
