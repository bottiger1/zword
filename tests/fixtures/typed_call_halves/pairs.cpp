// The low half of a `double` and a whole `float` given to variables that the
// text declares together (`float v1, v2;`).
#include "halves.h"

struct Body { float part; float rest; double mass; double pull; };

extern "C" {
int count;
NI void tick(int k) { count += k; }
NI double wide_one(Body *body, int k) { count += k; return k & 1 ? body->mass : body->pull; }
NI float slim_one(Body *body, int k) { count -= k; return k & 1 ? body->part : body->rest; }
NI double wide_two(Body *body, int k) { count += k; return k & 1 ? body->mass : body->pull; }
NI float slim_two(Body *body, int k) { count -= k; return k & 1 ? body->part : body->rest; }
}

EX int in_cases(Body *body, int k) {
    float value = 0;
    switch (k & 7) {
    case 0: tick(3);
    case 1: value = low(wide_one(body, k)); break;
    case 2: tick(1); value = slim_one(body, k); break;
    case 3: value = low(wide_one(body, k + 1));
    case 4: tick(5); break;
    case 6: slim_one(body, 1); value = low(wide_one(body, 2));
    }
    body->part = value;
    return k;
}

EX int in_sum(Body *body, int k) {
    body->part = (k & 1 ? low(wide_two(body, k)) : slim_two(body, k)) +
                 (k & 2 ? slim_two(body, 1) : low(wide_two(body, 2)));
    return k;
}
