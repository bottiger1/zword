/* What g++ -O2 keeps over a call of a function it sees into (-fipa-ra). */
#define NOINLINE __attribute__((noinline))
#define EXPORT extern "C" __attribute__((visibility("default")))
struct State {
    int count;
    float limit, total;
};

extern "C" {
/* Writes XMM0 and never RAX. */
NOINLINE static void note(State *s, float y) { s->total += y; }
NOINLINE static void note_two(State *s, float x, float y) { s->total += x * y; }
NOINLINE static void set_count(State *s, int n) { s->count ^= n; }
NOINLINE static int sum(int n, ...) {
    __builtin_va_list list;
    __builtin_va_start(list, n);
    int all = 0;
    while (n-- > 0) all += __builtin_va_arg(list, int);
    __builtin_va_end(list);
    return all;
}
}

/* Takes the second float of the pair in XMM0: shufps xmm0, xmm0, 85. */
struct Pair {
    float a, b;
};
NOINLINE __attribute__((visibility("hidden"))) float high(State *s, Pair p) {
    s->count++;
    return p.b * s->limit;
}

/* mov eax, 3 before the call of note. */
EXPORT int constant(State *s, float, float y) {
    int result = 3;
    if (y < s->limit) note(s, y);
    return result;
}
/* One path alone: the 2 may be the number of XMM arguments in AL. */
EXPORT int counted(State *s, float x, float y) {
    note_two(s, y, x);
    return 2;
}
EXPORT float takes_high(State *s, float x, float y) { return high(s, Pair{x, y}) + 1.0f; }
/* The seventh and eighth argument are pushed below an array it indexes. */
EXPORT int indexed(int k) {
    int a[4] = {k, k + 1, k + 2, k + 3};
    a[k & 3] += 5;
    return sum(7, 1, 2, 3, 4, 5, a[(k + 1) & 3], 77) + a[(k + 2) & 3];
}
/* Two pushed arguments are popped on one path alone: pop rdx; pop rcx. */
EXPORT int joined(State *s, int k) {
    int result = k * 3;
    if (s->count > k) result = sum(7, 1, 2, 3, 4, 5, k, s->count);
    set_count(s, result);
    return sum(3, k, result, s->count);
}
/* EAX is loaded for all paths; esi is returned on one. */
EXPORT int loaded(State *s, float, float y, int k) {
    int count = s->count;
    if (k > 2) return count + count;
    if (k > 0) return k;
    note(s, y);
    return count;
}
struct Two {
    long a, b;
};
NOINLINE __attribute__((visibility("hidden"))) Two halves(State *s, long n) {
    s->count++;
    return {n >> 1, n - (n >> 1)};
}
/* mov rsi, rdx: the variable argument is the second result of halves. */
EXPORT int passes_second(State *s, long n) { return sum(1, halves(s, n).b) + 1; }
/* Stores two floats at once: unpcklps xmm0, xmm1; movlps [rdi + 4], xmm0. */
NOINLINE __attribute__((visibility("hidden"))) void both(State *s, float x, float y) {
    s->limit = x;
    s->total = y;
}
EXPORT int stores_both(State *s) {
    both(s, 1.5f, s->total);
    return s->count;
}
