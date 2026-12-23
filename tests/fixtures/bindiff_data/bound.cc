// Calls of a function the library exports, for a build that binds them by
// its name and one that binds them to its address (build.sh). EDIT changes
// one constant of each function whose name says so, and what `pair` holds.
#ifdef EDIT
#define OF(before, after) (after)
#else
#define OF(before, after) (before)
#endif

struct Pair {
  int one, two;
};

// Weak: the compiler takes no value of it for known.
extern __attribute__((weak, visibility("hidden"))) const Pair pair;

__attribute__((noipa)) int helper(int n) { return n * 11 + 3; }
__attribute__((noipa)) int edited_helper(int n) { return n * OF(13, 17) + 5; }

// The code is the same and the callee is; how it is bound is not.
int calls(int n) { return helper(n + 1) * 7; }

// The callee is another function by the edit, which its own row says.
int calls_edited(int n) { return edited_helper(n + 2) * 7; }

// An edit beside the call.
int edited_calls(int n) { return helper(n + 1) * OF(9, 19); }

// Another callee.
int other_callee(int n) { return OF(helper, edited_helper)(n + 4) * 5; }

// A value of read-only memory.
void reads(Pair *to) { *to = pair; }

// An address the code makes up, as a program that stops itself writes to:
// a number, whatever a library that lies there before it is loaded holds.
void stops() { *(volatile int *)0x358 = -1; }
void stops_edited() { *(volatile int *)OF(0x358, 0x360) = -1; }

const Pair pair = OF((Pair{6, 9}), (Pair{26, 8}));
