// Arrays of the stack indexed by something the function does not bound, beside
// values the text shows by a name of their own: a parameter on the stack, one
// in its home slot. For `[c - '0']` the compiler takes 48 elements off the
// address the index is added to.
#ifdef _WIN32
#define EXPORT extern "C" __declspec(dllexport)
#define KEPT __declspec(noinline)
#else
#define EXPORT extern "C" __attribute__((visibility("default")))
#define KEPT __attribute__((noinline, noclone))
#endif

struct Pair {
    int count[2];
};
struct Marks {
    char on[8];
};

EXPORT KEPT int twice(int value) {
    return value * 2 + 1;
}
EXPORT KEPT void fill(int *numbers, int count) {
    for (int i = 0; i < count; i++) numbers[i] = i * i;
}

// The structure is a stack argument: `count[digit - '0']` is one of its two
// numbers, and both are read afterwards.
EXPORT int biased_argument(int a, int b, int c, int d, int e, int f, Pair pair, long long digit) {
    pair.count[0] = twice(a);
    pair.count[digit - '0'] += 5;
    return pair.count[0] + pair.count[1] * 3 + b + c + d + e + f;
}

// Under Microsoft x64 the structure is in the home slot of RCX.
EXPORT int biased_home(Marks marks, const char *text) {
    for (int i = 0; i < 8; i++) marks.on[i] = (char)twice(i);
    while (*text) marks.on[*text++ - '0'] = 1;
    return marks.on[0] + marks.on[1] * 3;
}

// A local array and, beside it, an argument on the stack that is read after
// a store with an index nobody bounds.
EXPORT int beside_argument(int a, int b, int c, int at, int e, int f, volatile int kept) {
    int numbers[16];
    fill(numbers, 16);
    numbers[at] = a;
    kept += b;
    return numbers[c] + kept + e + f;
}

// The same with an index the code bounds to the array.
EXPORT int bounded_beside_argument(int a, int b, int c, int at, int e, int f, volatile int kept) {
    int numbers[16];
    fill(numbers, 16);
    numbers[at & 15] = a;
    kept += b;
    return numbers[c & 15] + kept + e + f;
}

// An index nobody bounds, and nothing shown apart from the array.
EXPORT int alone(int a, int at) {
    int numbers[16];
    fill(numbers, 16);
    return numbers[at] + a;
}

#ifdef _WIN32
// A frame of more than a page: the stack probe is called before it is
// allocated and is left no space in it, so `numbers` starts at its lowest byte.
EXPORT int probed(int a, int at, int c, int d, volatile int kept) {
    volatile int numbers[2000];
    for (int i = 0; i < 2000; i++) numbers[i] = i * a;
    return numbers[at] + kept;
}

// The compiler steps the index of the loop by 16 before the four stores of 16
// bytes, so they are at `numbers - 16 + i`, below the frame, and up.
EXPORT int unrolled(int a, int at, int c, int d, volatile int kept) {
    int numbers[64];
    for (int i = 0; i < 64; i++) numbers[i] = i * 3 ^ a;
    return numbers[at] + kept;
}
#else
// The handler indexes the array and reads the argument on the stack.
EXPORT int handled(int a, int b, int c, int at, int e, int f, Pair pair) {
    int numbers[8];
    fill(numbers, 8);
    try {
        fill(numbers, a);
    } catch (...) {
        fill(pair.count, numbers[at]);
        twice(pair.count[1]);
        throw;
    }
    return numbers[b] + pair.count[0];
}
#endif
