/* Conversions after the function loads MXCSR itself, compiled for the
   mxcsr_set fixture (see README.md): the rounding control is no longer
   the default the text otherwise assumes. */

/* No C library: skip the header that declares _mm_malloc. */
#define __MM_MALLOC_H
#include <xmmintrin.h>

float toward_zero(double x) {
    unsigned int csr = _mm_getcsr();
    _mm_setcsr(csr | 0x6000);
    float r = (float)x;
    _mm_setcsr(csr);
    return r;
}

float nearest(double x) { return (float)x; }

int entry(void) { return 1; }
