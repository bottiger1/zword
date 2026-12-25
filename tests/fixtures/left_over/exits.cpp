// Functions that end in a call: some return nothing, some a value in nearly
// or exactly the same code.
struct Queue {
    int count;
    int limit;
    Queue *next;
    Queue *last;
};

#define API extern "C" __declspec(dllexport) __declspec(noinline)

volatile int seen;

API int parse(Queue *q, char *text) {
    seen = q->count;
    text[0] = (char)seen;
    return seen > 4 ? -seen : 0;
}
API long long drain(Queue *q) { seen = q->count; q->count = 0; return seen; }
API void reset(Queue *q) { seen = q->limit; q->count = 1; }

// The pointer it compares, or a jump to `drain`.
API void drain_unless_last(Queue *q) {
    if (q->next != q->last) drain(q);
}

// The same code, and a value: `uses_low` reads it.
API long long drain_or_last(Queue *q) {
    if (q->next != q->last) return drain(q);
    return (long long)q->last;
}
API long long uses_last(Queue *q) { return drain_or_last(q) + 1; }

// What the call before the last store left, or a jump to `drain`.
API void drain_one(Queue *q, int second) {
    if (second) {
        drain(q->next);
        seen = 4;
        return;
    }
    drain(q);
}

// Only a jump to `reset`. No call of either reads eax.
API void reset_next(Queue *q) { reset(q->next); }
API void reset_both(Queue *q) {
    reset(q);
    seen = 1;
    reset_next(q);
    seen = 2;
}

// Nobody calls it: the code of `void` as well.
API long long drain_last(Queue *q) {
    seen = 3;
    return drain(q);
}

// The error is handed on where it is not zero, or negative. The buffer
// keeps the last call from being a jump.
API int parse_twice(Queue *q) {
    char text[64];
    int error = parse(q, text);
    if (error != 0) return error;
    return parse(q->next, text);
}
API int parse_negative(Queue *q) {
    char text[64];
    int error = parse(q, text);
    if (error < 0) return error;
    return parse(q->next, text);
}

// `drain(q); seen = 4;` with and without the result returned: only the
// caller tells.
API void drain_and_note(Queue *q) { drain(q); seen = 4; }
API int drained(Queue *q) {
    int count = (int)drain(q);
    seen = 5;
    return count;
}
API int uses_drained(Queue *q) { return drained(q) * 3; }

// The zero both store is in rax: `return 0;` needs no instruction of its
// own. Nobody calls the first two.
API int clear(Queue *q) {
    q->next = 0;
    q->last = 0;
    q->count = 0;
    return 0;
}
API void forget(Queue *q) {
    q->next = 0;
    q->last = 0;
    q->limit = 0;
}
API void drop(Queue *q) {
    q->last = 0;
    q->next = 0;
    q->limit = 0;
}
API void drop_both(Queue *q) {
    drop(q->last);
    drop(q);
    seen = 6;
}
