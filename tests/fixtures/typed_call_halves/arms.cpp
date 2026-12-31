// The low half of a `double` taken behind a condition the text writes on one
// line, `if (c) y = low(deep(..));`.
#include "halves.h"

struct Body { float part; float rest; double mass; double pull; };

extern "C" {
int count;
NI double deep(Body *body, int k) { count += k; return k & 1 ? body->mass : body->pull; }
}

EX int one_armed(Body *body, int k) {
    float x = body->part, y = body->rest;
    while (k-- > 0) {
        float t = x;
        x = low(deep(body, k));
        y = k & 1 ? t : low(deep(body, k + 1));
        if (x > y) break;
    }
    body->part = x;
    body->rest = y;
    return k;
}
