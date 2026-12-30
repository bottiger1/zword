// Callers that keep only the low half of the `double` a function returns, and
// callers of other functions that keep the whole result.
#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport)
#define NI __declspec(noinline)
typedef unsigned long long size;
#pragma intrinsic(memcpy)
#else
#define EX extern "C" __attribute__((visibility("default")))
#define NI __attribute__((noinline, noclone, noipa))
typedef unsigned long size;
#endif
extern "C" void *memcpy(void *, const void *, size);
extern "C" double sin(double);
extern "C" double cos(double);
extern "C" float sinf(float);

struct Body {
    float part;
    float rest;
    double mass;
    double pull;
};

extern "C" NI double wide(Body *body, double by) { return body->mass * by + body->pull; }
extern "C" NI double broad(Body *body, double by) { return body->mass - by * body->pull; }
extern "C" NI float narrow(Body *body, float by) { return body->rest * by + 1.0f; }

static inline float low(double value) {
    float half;
    memcpy(&half, &value, 4);
    return half;
}

EX int half_broad(Body *body, int k) { body->part = low(broad(body, body->pull)); return k; }
EX int whole_wide(Body *body, int k) { body->mass = wide(body, body->pull); return k; }
EX int whole_narrow(Body *body, int k) { body->part = narrow(body, body->rest); return k; }
EX int half_cos(Body *body, int k) { body->part = low(cos(body->mass)); return k; }
EX int whole_sin(Body *body, int k) { body->mass = sin(body->mass); return k; }
EX int whole_sinf(Body *body, int k) { body->part = sinf(body->rest); return k; }

EX int scaled_broad(Body *body, int k) { body->part = low(broad(body, body->pull)) * body->rest; return k; }
EX int scaled_cos(Body *body, int k) { body->part = low(cos(body->mass)) * body->rest; return k; }

// One variable for the half of the `double` and for a `float`.
EX int either(Body *body, int k) {
    float value = k > 3 ? low(broad(body, body->pull)) : narrow(body, body->rest);
    body->part = value;
    body->rest = value;
    return k;
}
