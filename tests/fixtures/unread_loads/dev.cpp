// Reads of volatile objects whose value the program does not use.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default"), noinline))
#endif

struct Device {
    volatile int status;
    int on;
    int two;
    volatile int data;
    volatile unsigned char small;
    volatile short half;
};

extern "C" {
extern volatile int counter;
volatile int counter = 1;
}

// A loop that only empties the device's queue.
API void drain(Device *d, int n) {
    while (n-- > 0)
        (void)d->data;
    d->on = 0;
}

// One arm of a test holds nothing but the read.
API void acknowledge(Device *d) {
    if (d->two > 3)
        (void)d->data;
    d->on = 1;
}

// Two reads are two reads.
API void twice(Device *d) {
    (void)d->status;
    (void)d->status;
    d->on = 3;
}

API int narrow(Device *d) {
    (void)d->small;
    (void)d->half;
    return d->two;
}

API int global(int x) {
    (void)counter;
    return x + 1;
}

// The read is the loop's own test: once an iteration, nothing besides.
API int wait(Device *d) {
    while (!(d->status & 1)) {
    }
    return d->two;
}

// Every value is used: no read is made for its effect.
API int sum(Device *d) {
    int kept[4];
    for (int i = 0; i < 4; i++)
        kept[i] = (&d->on)[i & 1];
    d->on = kept[0] + kept[1];
    return kept[2] + kept[3];
}

// A local of the function's own frame is no device.
API int local(int x) {
    volatile int seen = x;
    (void)seen;
    return x * 3;
}
