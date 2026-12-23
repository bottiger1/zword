// Functions of the image's own that return nothing and end with a read of a
// volatile object: the value is left in EAX, and no caller reads it.
#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#define OWN static __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default"), noinline))
#define OWN static __attribute__((noinline))
#endif
struct Device {
    volatile int status;
    int on;
    int two;
    volatile int data;
};
extern "C" int done;
int done;

OWN void settle(Device *d) {
    if (d->two) {
        (void)d->data;
    } else {
        d->on = 5;
        (void)d->status;
    }
    d->two = 1;
}
API void calls_settle(Device *d) {
    settle(d);
    done = 2;
}
