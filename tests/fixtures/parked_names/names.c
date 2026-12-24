/* Local variables a compiler keeps in the frame, with debug information that
   names their slots. Built by GCC 13 without optimisation and at -O2, and by
   MSVC cl with a PDB (build.sh). */
#ifdef _MSC_VER
#define API __declspec(dllexport) __declspec(noinline)
int _fltused;
#else
#define API __attribute__((noinline))
#endif

struct item {
    int count;
    float rate;
    struct item *next;
};
int seen;
struct item first;

API int work(int n) { return n * 5 - 3; }
API unsigned uwork(int n) { return (unsigned)n * 7u; }
API float half(float x) { return x * 0.5f; }
API struct item *find(int n) { return n > 3 ? &first : first.next; }

/* One value in one variable, read twice. */
API int once(int a) {
    int sum = work(a);
    seen = sum + 4;
    return sum;
}

/* The sign counts: an arithmetic shift, a signed comparison. */
API int signs(int a) {
    int left = work(a);
    if (left < 9) seen = left >> 3;
    return left / 4;
}
API long long wide(int a) {
    unsigned low = uwork(a);
    seen = (int)(low >> 3);
    return (long long)low + a;
}

/* A pointer and a number. */
API int member(int a) {
    struct item *it = find(a);
    seen = it->count;
    return it->next != 0;
}
API float ratio(float x) {
    float mid = half(x);
    first.rate = mid;
    return mid * mid;
}

/* The value is `from` and `to`: no name says both. */
API int both(int a) {
    int from = work(a);
    int to = from;
    seen = to + 1;
    return from + to * a;
}

/* One variable with two values, one after the other. */
API int again(int a) {
    int step = work(a);
    seen = step + 1;
    step = work(a + 1);
    seen = step * step;
    return step;
}

/* Kept in the frame at every level: at -O2 the variables of the two scopes
   share a slot. */
API int kept(int a) {
    volatile int stay = work(a);
    seen = a;
    return stay;
}
API int scopes(int a) {
    {
        volatile int left = work(a);
        seen = left;
    }
    {
        volatile int right = work(a + 1);
        seen = right;
    }
    return a;
}
