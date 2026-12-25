// Members another thread may store, read by plain loads: the debug
// information calls them `int`. Nothing here is ever run.
// Built like mirrors.cpp (build.sh).
#include <intrin.h>
#define EXPORT extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)

struct Queue {
    int count;
    int seen;
    long users;
    Queue *next;
};
Queue queue;
volatile int spins;

static inline int load(const int &of) { return *(const volatile int *)&of; }
NOINLINE void rest(int more) { spins = spins + more; }

// One load, two uses.
EXPORT int share(int more) {
    int count = load(queue.count);
    if (count == 0) {
        rest(more);
        count = load(queue.count);
    }
    queue.seen = more;
    if (count == 0) return -1;
    return 1000 / count;
}
// A loop that waits for the store of another thread.
EXPORT int wait_for(int more) {
    int count = load(queue.count);
    while (count == 0) {
        rest(more);
        count = load(queue.count);
    }
    queue.seen = count;
    return 1000 / count;
}
// Beside a fence, and beside an operation on a member that is atomic.
EXPORT int behind_fence(int more) {
    int count = load(queue.count);
    if (count == 0) {
        rest(more);
        _mm_mfence();
        count = load(queue.count);
    }
    queue.seen = more;
    if (count == 0) return -1;
    return 1000 / count;
}
EXPORT int while_used(int more) {
    _InterlockedIncrement(&queue.users);
    int count = load(queue.count);
    if (count == 0) {
        rest(more);
        count = load(queue.count);
    }
    queue.seen = more;
    if (count == 0) return -1;
    return 1000 / count;
}
// The fences that order loads or stores alone.
EXPORT int behind_loads(int more) {
    int count = load(queue.count);
    if (count == 0) {
        rest(more);
        _mm_lfence();
        count = load(queue.count);
    }
    queue.seen = more;
    if (count == 0) return -1;
    return 1000 / count;
}
EXPORT int behind_stores(int more) {
    int count = load(queue.count);
    if (count == 0) {
        rest(more);
        _mm_sfence();
        count = load(queue.count);
    }
    queue.seen = more;
    if (count == 0) return -1;
    return 1000 / count;
}
