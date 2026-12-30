// A function gives another thread the address of a member of an object in its
// frame, as in waits.cpp, but no instruction stores a constant frame address:
// it is chosen, indexed, or half of a vector (build.sh). The thread goes back
// from the member to the object and writes `first`, `second` and `last`.
#include <atomic>
#ifdef _MSC_VER
#define SHARED __declspec(dllexport)
#define API extern "C" SHARED __declspec(noinline)
#define INLINE static __forceinline
#else
#define SHARED __attribute__((visibility("default")))
#define API extern "C" SHARED __attribute__((noinline))
#define INLINE static inline __attribute__((always_inline))
#endif
#include <emmintrin.h>

struct job {
    int first, second;
    std::atomic<int> state;
    int last;
};

extern "C" {
SHARED std::atomic<std::atomic<int> *> queue;
SHARED __m128i both;
SHARED int count;
}

INLINE void fill(job &j, int k) {
    j.first = k;
    j.second = k + 1;
    j.last = k * 7;
}

INLINE int sum(const job &j) {
    return j.first * 3 + j.second * 5 + j.last * 7;
}

INLINE void wait(std::atomic<int> *state) {
    state->store(1, std::memory_order_release);
    while (state->load(std::memory_order_acquire) == 1)
        ;
}

// A branch chooses the object.
API int joined(int k, int which) {
    job j, i;
    j.state.store(0, std::memory_order_relaxed);
    i.state.store(0, std::memory_order_relaxed);
    std::atomic<int> *state;
    if (which) {
        count++;
        state = &j.state;
    } else {
        count += k;
        state = &i.state;
    }
    queue.store(state, std::memory_order_release);
    fill(j, k);
    fill(i, k * 2);
    wait(state);
    return sum(j) * 2 + sum(i);
}

// A branch chooses the object or one of the caller.
API int offered(int k, int which, std::atomic<int> *other) {
    job j;
    j.state.store(0, std::memory_order_relaxed);
    std::atomic<int> *state = other;
    if (which) {
        count++;
        state = &j.state;
    }
    queue.store(state, std::memory_order_release);
    fill(j, k);
    wait(state);
    return sum(j);
}

// A conditional move chooses it.
API int picked(int k, int which) {
    job j, i;
    j.state.store(0, std::memory_order_relaxed);
    i.state.store(0, std::memory_order_relaxed);
    std::atomic<int> *state = (which & 1) ? &j.state : &i.state;
    queue.store(state, std::memory_order_release);
    fill(j, k);
    fill(i, k * 2);
    wait(state);
    return sum(j) * 2 + sum(i);
}

// The member of the object chosen: a constant is added after the choice.
API int stepped(int k, int which) {
    job j, i;
    j.state.store(0, std::memory_order_relaxed);
    i.state.store(0, std::memory_order_relaxed);
    job *chosen;
    if (which) {
        count++;
        chosen = &j;
    } else {
        count += k;
        chosen = &i;
    }
    chosen->last = k;
    queue.store(&chosen->state, std::memory_order_release);
    fill(j, k);
    fill(i, k * 2);
    wait(&chosen->state);
    return sum(j) * 2 + sum(i);
}

// An index chooses it.
API int indexed(int k, unsigned which) {
    job j[2];
    j[0].state.store(0, std::memory_order_relaxed);
    j[1].state.store(0, std::memory_order_relaxed);
    std::atomic<int> *state = &j[which & 1].state;
    queue.store(state, std::memory_order_release);
    fill(j[0], k);
    fill(j[1], k * 2);
    wait(state);
    return sum(j[0]) * 2 + sum(j[1]);
}

// Both addresses are stored at once, as the halves of a vector.
API int halves(int k) {
    job j, i;
    j.state.store(1, std::memory_order_relaxed);
    i.state.store(1, std::memory_order_relaxed);
    _mm_store_si128(&both, _mm_set_epi64x((long long)&i.state, (long long)&j.state));
    fill(j, k);
    fill(i, k * 2);
    count = 1;
    wait(&j.state);
    return sum(j) * 2 + sum(i);
}
