/* Functions that keep their order in both builds, with one function of
   code seventeen others share between each two of them; a function that
   moves from the start (base) to the end (EDIT); a function only base has
   at the start, and one of like code only EDIT has at the end.
   See README.md. */
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport) __declspec(noinline)
#else
#define EXPORT __attribute__((visibility("default"), noinline))
#endif

typedef int (*go_fn)(int);

#ifndef EDIT
EXPORT int go_moved(int x) { return x * 977 + 5; }
EXPORT int go_gone(int x) { return (x + 1000) * 31 - (x >> 3); }
#endif

#define ANCHOR(k) \
    EXPORT int go_a##k(int x) { return (x ^ (k * 131 + 17)) * (k * 2 + 3); }
#define TWIN(k) \
    EXPORT int go_t##k(go_fn f) { return f(7) + 1; }

ANCHOR(0) TWIN(0) ANCHOR(1) TWIN(1) ANCHOR(2) TWIN(2) ANCHOR(3) TWIN(3)
ANCHOR(4) TWIN(4) ANCHOR(5) TWIN(5) ANCHOR(6) TWIN(6) ANCHOR(7) TWIN(7)
ANCHOR(8) TWIN(8) ANCHOR(9) TWIN(9) ANCHOR(10) TWIN(10) ANCHOR(11) TWIN(11)
ANCHOR(12) TWIN(12) ANCHOR(13) TWIN(13) ANCHOR(14) TWIN(14) ANCHOR(15) TWIN(15)
ANCHOR(16) TWIN(16) ANCHOR(17) TWIN(17) ANCHOR(18)

#ifdef EDIT
EXPORT int go_moved(int x) { return x * 977 + 5; }
EXPORT int go_added(int x) { return (x + 2000) * 31 - (x >> 3); }
#endif
