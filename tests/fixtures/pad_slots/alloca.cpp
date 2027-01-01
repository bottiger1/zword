// A function whose stack pointer has no fixed place in its frame (`alloca`),
// and a catch handler that passes two arguments on the stack.
typedef unsigned long u64;
extern "C" volatile u64 on;
extern "C" u64 may(u64 value);
extern "C" void touch(void *buffer);
extern "C" void trace(u64 a, u64 b, u64 c, u64 d, u64 e, u64 f, u64 g, u64 h);

// Nothing but the body sets `kept`.
extern "C" u64 logs(u64 n) {
    volatile u64 kept = n;
    touch(__builtin_alloca(n));
    try {
        may(1);
    } catch (int) {
        if (on)
            trace(1, 2, 3, 4, 5, 6, on, 77);
    }
    return kept;
}
