/* A float a call returned, handed on as the function's own result: on
 * one path unchanged, on others adjusted. A function that only leaves a
 * call's float result in XMM0 and returns an integer computed after it
 * (fr_left) shows no float result. */
#include "t1corpus.h"

T1_NOINLINE T1 float fr_rem(float a, float b) { return a - b * (float)(int32_t)(a / b); }
T1_NOINLINE T1 float fr_getf(int64_t a) { return (float)(a & 0xffff) * 0.25f + 1.0f; }

float (*volatile fr_prem)(float, float) = fr_rem;
float (*volatile fr_pgetf)(int64_t) = fr_getf;

/* An angle difference wrapped into (-180, 180]. */
T1 float fr_wrap(float a, float b) {
    float r = fr_prem(a - b, 360.0f);
    if (a > b) {
        if (r >= 180.0f) r -= 360.0f;
    } else if (r <= -180.0f) {
        r += 360.0f;
    }
    return r;
}
/* A call's result adjusted on one path only. */
T1 float fr_clamp(float a) {
    float r = fr_prem(a, 90.0f);
    if (r < 0.0f) r += 90.0f;
    return r;
}
/* The call's float result is left in XMM0, unread; the result is RAX. */
T1 int64_t fr_left(int64_t a) {
    fr_pgetf(a + 1);
    return a * 3 + 5;
}
