// A library in two releases that differ in constants without a name.
#define LATER (LEVEL - 1)
#if LEVEL > 1
#define CHANGED(old, later) later
#else
#define CHANGED(old, later) old
#endif
#include <emmintrin.h>
#ifdef _MSC_VER
#define CODE extern "C" __declspec(dllexport)
#define THREAD static __declspec(thread)
#define STEP(n) CODE __declspec(noinline) void step_##n(int x) { static volatile int kept; kept = x + n; }
#else
#define CODE extern "C"
#define THREAD static thread_local __attribute__((tls_model("initial-exec")))
#define STEP(n) extern "C" void step_##n(int);
#endif
STEP(1) STEP(2) STEP(3) STEP(4) STEP(5) STEP(6) STEP(7)

CODE float scale_float(float x) { return x * CHANGED(1.25f, 1.375f); }
CODE double scale_double(double x) { return x * CHANGED(1.25, 1.375); }
CODE void scale_vector(__m128d *x) {
    *x = _mm_mul_pd(*x, CHANGED(_mm_setr_pd(1, 2), _mm_setr_pd(1, 2.5)));
}
CODE void one_more(__m128d *x) {
    x[0] = _mm_mul_pd(x[0], _mm_setr_pd(3, 4));
    if (LATER) x[1] = _mm_mul_pd(x[1], _mm_setr_pd(5, 6));
}
CODE float same_float(float x, int *out) { *out = 5 + LATER; return x * 0.75f; }
CODE void no_data(int *out) { *out = 7 + LATER; }

CODE int from_list(int i) {
    static const int list[6] = {1, 2, 3, 4, 5, 6 + LATER};
    return list[i];
}
THREAD int depth = 3 + LATER;
CODE int of_thread(int *out) { *out = 9 + LATER; return depth++; }

// Case 5 is case 7 in release 2: the table has two entries more.
CODE void reordered(int k) {
    switch (k) {
    case 0: step_1(7); break;
    case 1: step_2(6); break;
    case 2: step_3(5); break;
    case 3: step_4(4); break;
    case 4: step_5(3); break;
    case CHANGED(5, 7): step_6(2); break;
    case 6: step_7(1); break;
    }
}
CODE void same_switch(int k, int *out) {
    *out = 11 + LATER;
    switch (k) {
    case 0: step_7(1); break;
    case 1: step_6(2); break;
    case 2: step_5(3); break;
    case 3: step_4(4); break;
    case 4: step_3(5); break;
    case 5: step_2(6); break;
    case 6: step_1(7); break;
    }
}
