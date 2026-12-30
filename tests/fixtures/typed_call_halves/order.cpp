// The low half of a `double` read where another call stands before it, and
// where one variable takes a half a second time.
#include "halves.h"

struct Body { float part; float rest; double mass; double pull; };

extern "C" {
int count;
NI void tick(int k) { count += k; }
NI double chosen(Body *body, int k) { count += k; return k & 1 ? body->mass : body->pull; }
NI double either(Body *body, int k) { count += k; return k & 1 ? body->mass : body->pull; }
NI double again(Body *body, int k) { count += k; return k & 1 ? body->mass : body->pull; }
}

EX int in_switch(Body *body, int k) {
    float value = 1;
    switch (k & 7) {
    case 1: value = low(chosen(body, k)); break;
    case 2: value = body->rest; break;
    case 3: tick(1); value = low(chosen(body, k)); break;
    case 5: value = 3;
    }
    body->part = value;
    return k;
}

EX int in_arm(Body *body, int k) {
    float value;
    if (k & 4) {
        value = low(either(body, k));
    } else {
        tick(1);
        value = low(either(body, k));
    }
    body->part = value;
    return k;
}

EX int in_loop(Body *body, int k) {
    float value = low(again(body, k));
    while (value > body->rest && k-- > 0) {
        tick(k);
        value = low(again(body, k));
    }
    body->part = value;
    return k;
}
