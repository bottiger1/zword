// A callee whose only use of its argument is to return it
// (`mov rax, rdi; ret`), and wrappers that hand their own argument on.
__attribute__((noinline, visibility("hidden"))) int low_of(long long a) { return (int)a; }

// Returns 2 * (int)a.
int twice(long long a) { return low_of(a) * 2; }

// Returns (int)a, through a tail call.
int same(long long a) { return low_of(a); }
