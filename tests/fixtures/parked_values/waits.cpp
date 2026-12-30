// A function gives another thread the address of a member of an object in its
// frame, stores members before it and waits. The other thread goes back from
// the member to the object and writes them, so they are read again after the
// wait (build.sh).
#include <atomic>
#ifdef _MSC_VER
#define SHARED __declspec(dllexport)
#define API extern "C" SHARED __declspec(noinline)
#else
#define SHARED __attribute__((visibility("default")))
#define API extern "C" SHARED __attribute__((noinline))
#endif

struct job {
    int first, second;
    std::atomic<int> state;
    int last;
};

extern "C" {
SHARED std::atomic<void *> queue;
SHARED std::atomic<int> flag;
}

API void give(void *p) {
    queue.store(p, std::memory_order_release);
}

// The address is in memory all threads reach, and no call follows.
API int queued(int k) {
    job j;
    j.last = k;
    j.second = k + 1;
    j.state.store(1, std::memory_order_relaxed);
    queue.store(&j.state, std::memory_order_release);
    j.first = k * 9;
    j.state.store(3, std::memory_order_release);
    while (j.state.load(std::memory_order_acquire) == 3)
        ;
    return j.second * 10 + j.first;
}

// One wait for each round of a loop.
API int rounds(int k, int count) {
    job j;
    j.state.store(0, std::memory_order_relaxed);
    give(&j.state);
    int sum = 0;
    for (int i = 0; i < count; i++) {
        j.first = k * i;
        j.state.store(1, std::memory_order_release);
        while (j.state.load(std::memory_order_acquire) == 1)
            ;
        sum += j.first;
    }
    return sum;
}

// The wait is for a global, the object is an array.
API int flagged(int k) {
    int a[4];
    a[2] = k;
    a[3] = k * 4;
    give(&a[2]);
    a[0] = k * 5;
    a[1] = k * 6;
    flag.store(1, std::memory_order_release);
    while (flag.load(std::memory_order_acquire) == 1)
        ;
    return a[0] * 3 + a[1] * 7;
}

// Not a loop: the thread is asked once.
API int asked(int k) {
    job j;
    j.state.store(0, std::memory_order_relaxed);
    give(&j.state);
    j.first = k * 7;
    j.state.store(1, std::memory_order_release);
    if (j.state.load(std::memory_order_acquire) == 2)
        return j.first;
    return 0;
}

// No address of the frame is given away: what the compiler keeps there for
// want of a register is the value, over a wait too.
API unsigned crowded(const unsigned *p, unsigned x) {
    unsigned a = p[0] * 3, b = p[9] ^ a, c = p[2] + b, d = p[17] * c, e = p[4] - d;
    unsigned f = p[25] ^ e, g = p[6] * f, h = p[33] + g, i = p[8] ^ h, j = p[41] * i;
    unsigned k = p[10] - j, l = p[49] + k, m = p[12] ^ l, n = p[57] * m, o = p[14] + n;
    while (flag.load(std::memory_order_acquire) == 1)
        ;
    x = (((x * a + b) * c ^ d) * e + f) * g ^ h;
    return ((((x * i + j) * k ^ l) * m + n) * o ^ a) * h + e;
}
