// Functions that return nothing, whose exits leave a callee's result in rax,
// and value functions that look alike.
#include <intrin.h>
struct Queue {
    int count;
    int limit;
    Queue *next;
};

#define API extern "C" __declspec(dllexport)
#define OUT extern "C" __declspec(dllexport) __declspec(noinline)

volatile int seen;

OUT bool ready(Queue *q) { seen = 1; return q->count < q->limit; }
OUT Queue *find(Queue *q, int limit) {
    while (q && q->limit != limit) q = q->next;
    return q;
}
OUT int drain(Queue *q) { seen = q->count; q->count = 0; return seen; }

// The false byte of `ready`, or a jump to `drain`.
API void drain_if_ready(Queue *q) {
    if (ready(q)) drain(q);
}

// The null pointer of `find`, or what `drain` left.
API void drain_twice(Queue *q, int limit) {
    Queue *found = find(q, limit);
    if (!found) return;
    drain(found);
    drain(q);
    seen = 0;
    drain(found->next);
    __nop();
}

// A value either way, in the code of `if (found) drain(found);`.
API int drained(Queue *q, int limit) {
    Queue *found = find(q, limit);
    return found ? drain(found) : 0;
}

// What the last call returned, and nothing beside it: not known.
API int drain_last(Queue *q) {
    seen = 3;
    return drain(q);
}
