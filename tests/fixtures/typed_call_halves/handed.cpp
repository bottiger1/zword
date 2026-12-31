// Results whose width the function's own code does not show, a tail call's, a
// pointer call's and one of vector operations, and callers that hand them on
// whole or keep 4 bytes. And a `float`, for comparison.
#include <emmintrin.h>
#include "halves.h"

struct Body { float part; float rest; double mass; double pull; };

extern "C" {
int count;
double total;
double (*ways[2])(Body *, int);
NI double deep(Body *body, int k) { count += k; return k & 1 ? body->mass : body->pull; }
NI void sink(int k, double value) { total += value * k; }
NI double tailed(Body *body, int k) { count++; return deep(body, k + 1); }
NI double pointed(Body *body, int k) {
    double value = ways[k & 1](body, k + 1);
    count++;
    return value;
}
NI double halved(Body *body, int k) { count--; return deep(body, k + 2); }
NI double signs(Body *body) {
    __m128d sign = _mm_set_sd(-0.0);
    count++;
    return _mm_cvtsd_f64(_mm_or_pd(_mm_andnot_pd(sign, _mm_set_sd(body->mass)),
                                   _mm_and_pd(sign, _mm_set_sd(body->pull))));
}
NI float slim(Body *body, int k) { count++; return k & 1 ? body->part : body->rest * 2; }
}

EX int use_tailed(Body *body, int k) { sink(k, tailed(body, k)); return k; }
EX int use_pointed(Body *body, int k) { sink(k, pointed(body, k)); return k; }
EX int use_signs(Body *body, int k) { sink(k, signs(body)); return k; }
EX int use_halved(Body *body, int k) { body->part = low(halved(body, k)); return k; }
EX int use_slim(Body *body, int k) { body->part = slim(body, k); return k; }
