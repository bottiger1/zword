// Results that stay in RAX over the last call, to functions the compiler
// knows leave RAX alone.
#ifdef _MSC_VER
#define NOINLINE static __declspec(noinline)
#define EXPORT extern "C" __declspec(dllexport)
extern "C" int _fltused = 0;
volatile int last_id, last_count;
volatile float last_price;
extern "C" void *_AddressOfReturnAddress(void);
#pragma intrinsic(_AddressOfReturnAddress)
#else
#define NOINLINE static __attribute__((noinline))
#define EXPORT extern "C"
static volatile int last_id, last_count;
static volatile float last_price;
#endif

struct Order {
    int id, count;
    float price;
};

NOINLINE void log_order(int id, int count) {
    last_id = id;
    last_count = count;
    last_id = 0;
}
NOINLINE void log_price(Order *order) { last_price = order->price * 3.0f; }
NOINLINE void log_next(int id) {
    log_order(id + 1, id);
    last_count = id;
}
NOINLINE int total(Order *order) { return order->count * order->id; }
NOINLINE double halve(int id) {
    last_id = id;
    return id * 0.5;
}
NOINLINE float cost(Order *order) { return order->price * order->price; }

NOINLINE void mark(Order *order) { order->count = 3; }
NOINLINE float same(float price) {
    last_id = 1;
    return price;
}

// The parameter is read after the call.
EXPORT int read_after(Order *order) {
    log_order(4, 5);
    return order->count;
}

// Read before the call, returned after it.
EXPORT int read_before(Order *order) {
    int id = order->id;
    order->count = 0;
    log_order(3, id);
    return id;
}

// The callee writes XMM0, but returns nothing.
EXPORT int over_float(Order *order) {
    int next = order->id + 7;
    log_price(order);
    return next;
}

// The callee makes a call itself.
EXPORT int over_nested(Order *order) {
    int id = order->id * 5;
    log_next(3);
    return id;
}

// What another call returned.
EXPORT int from_call(Order *order) {
    int sum = total(order);
    log_order(3, 4);
    return sum;
}

EXPORT int either(Order *order, int more) {
    int id = order->id * 5;
    if (more > 3) {
        log_next(3);
        return id;
    }
    log_order(4, more);
    return id + 1;
}

// Loaded for the return alone; what the callee returns is not used.
EXPORT int over_convert(Order *order, int more) {
    int id = order->id;
    order->id = 9;
    halve(more);
    return id;
}

// These two return nothing.
EXPORT void stored(Order *order) {
    order->count = order->id * 3;
    log_next(7);
}
EXPORT void stored_call(Order *order) {
    order->count = total(order);
    log_next(7);
}

// The result of the last call.
EXPORT float handed_on(Order *order) {
    order->count = total(order);
    return cost(order);
}

// `price` stays in XMM0 over the call of a function that takes a pointer.
EXPORT float over_mark(Order *order, float x, float y) {
    float price = order->price;
    mark(order);
    return price + y;
}

// XMM0 holds the argument of `same`, which returns it.
EXPORT float through(Order *order, float x, float y) {
    return same(order->price * x) + y;
}

#ifdef _MSC_VER
#define BLEND                                                                  \
    float d = a * b, e = b * c, f = a - c, g = a + b, h = c - b;               \
    float i = d * e, j = d - g, k = e * f;                                     \
    order->price = a * d + b * e + c * f + g * h + i * j - k;                  \
    order[1].price = (a + d) * (b + e) * (c + f) * (g + h) * (i + j) * k;

// Returns nothing and calls nothing. The prologue copies RSP to RAX to save
// registers, and RAX still holds that copy at the return.
EXPORT void blend(Order *order, float a, float b, float c) { BLEND }

// The same body; the address is the result.
EXPORT void *blend_slot(Order *order, float a, float b, float c) {
    BLEND
    return _AddressOfReturnAddress();
}

// The address is stored and returned; nothing is saved.
EXPORT void *stored_slot(void **place) {
    return *place = _AddressOfReturnAddress();
}
#endif
