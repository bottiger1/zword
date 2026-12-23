#include "order.h"
DATA int left, total;

/* The test of a `while` compilers put at the end of the body, with a copy
   before the loop: both read the text. */
API int letters(const char *s) {
    int n = 0;
    while (*s != 0) {
        n += probe(*s);
        s++;
    }
    return n;
}
/* The test reads memory the body writes. */
API void drained(struct item *it) {
    while (it->n > 0) {
        sink(it->key);
        it->n = probe(it->n);
    }
    sink(3);
}
/* `continue` runs the step. */
API int skipped(int *p, int n) {
    int i, sum = 0;
    for (i = 0; i < n; i++) {
        int v = probe(p[i]);
        if (v == 3) continue;
        sink(v);
        if (probe(v) > 9) continue;
        sum += v;
        sink(i);
    }
    return sum;
}
/* A chain, and what an item holds. */
API int chain(struct item *it) {
    int n = 0;
    for (; it; it = it->next) {
        if (it->key < 0) continue;
        n += probe(it->a);
    }
    return n;
}
/* The body runs once at least: no `while`. */
API void once_at_least(int n) {
    int i = 0;
    do {
        sink(i);
        i++;
    } while (i < n);
}
/* The guard is another one than the test: it stays. */
API void other_guard(int n) {
    int i = 0;
    if (n > 5) {
        do {
            sink(i);
            i += 2;
        } while (probe(i) < n);
    }
    sink(4);
}
/* The last test leaves by more than a jump behind the loop. */
API int tested_last(int *p, int n) {
    int v;
    do {
        v = probe(*p++);
        if (v < 0) return -1;
        sink(v);
    } while (v != n);
    sink(5);
    return total;
}
/* A loop whose one way out before its test runs what follows it. */
API int retried(int n) {
    int v;
    do {
        v = probe(n);
        if (v > 7) { sink(v); return 1; }
        n--;
    } while (n != left);
    return 0;
}
/* Tests that go on with the next pass of a `for`, which runs its step. */
API void stepped(int n) {
    int i;
    for (i = 0; i < n; i++) {
        sink(70);
        if (!probe(71)) continue;
        sink(72);
        if (probe(73)) {
            sink(74);
            if (probe(75)) { sink(76); if (probe(77)) { sink(78); sink(79); } }
        }
        sink(80);
    }
    sink(81);
}
/* What is found leaves by a flag. */
API int found(int *p, int n) {
    int i = 0, hit = 0;
    do {
        sink(i);
        if (probe(p[i]) == 4) { hit = 1; break; }
        i++;
    } while (i < n);
    sink(90);
    return probe(hit);
}
