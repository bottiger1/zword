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

#ifdef _MSC_VER
// The last call is a jump, and RAX holds what the read before it left. The
// result is the one `cost` or `halve` leaves in XMM0.
EXPORT float flush_cost(volatile int *port, Order *order) {
    (void)*port;
    return cost(order);
}
EXPORT double flush_halve(volatile int *port, int id) {
    (void)*port;
    return halve(id);
}

NOINLINE int pick(Order *order, int most) {
    if (most > 1)
        return order->count;
    order->count = most;
    return 0;
}
NOINLINE void restock(Order *order) {
    total(order);
    order->price = 3.0f;
}
NOINLINE void limit(Order *order, int most) {
    if (most > 2)
        order->count = order->id * most;
    else
        order->price = 1.0f;
}
NOINLINE void scale(Order *order) { order->price = order->price * order->price; }

// `x` and `y` arrive in XMM1 and XMM2; no parameter is in RDX or R8.
EXPORT int swapped(Order *order, float x, float y) {
    int count = order->count;
    restock(order);
    for (int i = 0; i < order->id; i++) {
        float before = x;
        limit(order, count);
        x = y * 0.5f;
        y = before;
        scale(order);
    }
    int last = pick(order, count);
    scale(order);
    return last - count;
}
#endif
