// The other unit's file-local helper of the same name (see names_a.cpp).
#define KEEP __attribute__((noinline, visibility("default")))
static int helper(int x) { return x * 5 - 1; }
KEEP int use_b(int x) { return helper(x) * 2; }
