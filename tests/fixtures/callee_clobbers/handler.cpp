#include "clobbers.h"

extern volatile num seen;
EXPORT NOINLINE void risks(num x, num y) {
    if (x == seen) throw y;
    seen = x;
}

/* Only the handler reads `b`, from where the function kept it. */
extern "C" NOINLINE num handles(num a, num b) {
    try {
        risks(a, 1);
    } catch (...) {
        return b * 7;
    }
    return 3;
}
