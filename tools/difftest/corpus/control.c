/* Control flow: counted and conditional loops with early exits, nested
 * loops with break and continue, dense and sparse switches (jump tables and
 * compare trees), fall-through, short-circuit conditions with side effects,
 * bounded recursion and small state machines. Loop counts are bounded by
 * masks; arithmetic that could overflow is unsigned. */
#include "t1corpus.h"

T1 uint32_t cf_sum_to(uint32_t n) {
    uint32_t s = 0;
    for (uint32_t i = 0; i < (n & 1023); i++) s += i * i;
    return s;
}
T1 int32_t cf_count_down(int32_t n) {
    int32_t c = 0;
    int32_t i = n & 255;
    while (i > 0) {
        c += i & 1 ? 3 : -1;
        i -= 2;
    }
    return c;
}
T1 uint32_t cf_do_while(uint32_t x) {
    uint32_t steps = 0;
    do {
        x = x & 1 ? x * 3 + 1 : x / 2;
        steps++;
    } while (x > 1 && steps < 200);
    return steps * 1000 + (x & 0xff);
}
T1 int32_t cf_break_continue(int32_t n, int32_t m) {
    int32_t s = 0;
    for (int32_t i = 0; i < (n & 63); i++) {
        if (i % 3 == 0) continue;
        if (i * (m & 15) > 200) break;
        s += i;
    }
    return s;
}
T1 int32_t cf_nested(int32_t a, int32_t b) {
    int32_t s = 0;
    for (int32_t i = 0; i < (a & 15); i++) {
        for (int32_t j = 0; j < (b & 15); j++) {
            if (j > i) break;
            if ((i + j) & 1) continue;
            s += i * 16 + j;
        }
    }
    return s;
}
T1 int32_t cf_early_return(int32_t a, int32_t b, int32_t c) {
    if (a == 0) return 1;
    if (b < 0) return 2;
    if (c > a && c > b) return 3;
    if ((uint32_t)a + (uint32_t)b == (uint32_t)c) return 4;
    return 5;
}
T1 int32_t cf_unsigned_wrap_loop(uint8_t start) {
    int32_t n = 0;
    for (uint8_t i = start; i != 0; i++) n++;
    return n;
}
T1 int32_t cf_while_scan(const uint8_t *p) {
    int32_t i = 0;
    while (i < 256 && p[i] != 0 && p[i] != 0x7f) i++;
    return i;
}

T1 int32_t cf_switch_dense(int32_t k) {
    switch (k) {
    case 0: return 10;
    case 1: return 22;
    case 2: return 31;
    case 3: return 47;
    case 4: return 53;
    case 5: return 61;
    case 6: return 79;
    case 7: return 83;
    default: return -1;
    }
}
T1 int32_t cf_switch_negative(int32_t k) {
    switch (k) {
    case -3: return 1;
    case -2: return 4;
    case -1: return 9;
    case 0: return 16;
    case 1: return 25;
    case 2: return 36;
    case 3: return 49;
    default: return 0;
    }
}
T1 int32_t cf_switch_sparse(uint32_t k) {
    switch (k) {
    case 1: return 1;
    case 10: return 2;
    case 100: return 3;
    case 1000: return 4;
    case 65536: return 5;
    case 0x80000000u: return 6;
    default: return 7;
    }
}
T1 int32_t cf_switch_fallthrough(int32_t k, int32_t v) {
    int32_t r = 0;
    switch (k & 7) {
    case 0: r += 1; /* fall through */
    case 1: r += 2; /* fall through */
    case 2: r += v & 0xff; break;
    case 3: r = 100; /* fall through */
    case 4: r *= 3; break;
    case 5:
    case 6: r = -(v & 0xff); break;
    default: r = 7;
    }
    return r;
}
T1 int64_t cf_switch_u8(uint8_t k) {
    switch (k) {
    case 'a': return 1;
    case 'b': return 2;
    case 'c': return 3;
    case 'd': return 4;
    case 'e': return 5;
    case 0xff: return 6;
    case 0x80: return 7;
    default: return (int64_t)k << 32;
    }
}
T1 int32_t cf_switch_in_loop(const uint8_t *p, int32_t n) {
    int32_t state = 0, out = 0;
    for (int32_t i = 0; i < (n & 63); i++) {
        switch ((p[i] + state) & 3) {
        case 0: state = 1; out += 1; break;
        case 1: state = 2; out ^= 5; break;
        case 2: state = 0; out = out * 2 & 0xffff; break;
        default: out -= 3; break;
        }
    }
    return out * 4 + state;
}

T1 int32_t cf_short_circuit(int32_t *p, int32_t a) {
    int32_t r = 0;
    if (a > 0 && (*p = a, a > 10)) r = 1;
    if (a < 0 || (p[1] = -1, a == 0)) r += 2;
    return r;
}
T1 int32_t cf_ternary_chain(int32_t a) {
    return a < -100 ? -2 : a < 0 ? -1 : a == 0 ? 0 : a < 100 ? 1 : 2;
}
T1 uint32_t cf_gcd(uint32_t a, uint32_t b) {
    while (b) {
        uint32_t t = a % b;
        a = b;
        b = t;
    }
    return a;
}
T1_NOINLINE T1 uint32_t cf_fib(uint32_t n) { return (n & 15) < 2 ? (n & 15) : cf_fib((n & 15) - 1) + cf_fib((n & 15) - 2); }
T1 uint32_t cf_fib_small(uint32_t n) { return cf_fib(n & 15); }
T1 int32_t cf_ackermann_tiny(int32_t m, int32_t n) {
    int32_t a = m & 1, b = n & 3;
    int32_t r = b + 1;
    if (a == 1) r = b + 2;
    return r;
}
T1 int32_t cf_goto_state(int32_t x) {
    int32_t n = 0;
again:
    if (n > 20) goto done;
    if (x & 1) {
        x = (int32_t)((uint32_t)x >> 1) ^ 0x5;
        n += 2;
        goto again;
    }
    if (x) {
        x >>= 1;
        n++;
        goto again;
    }
done:
    return n * 100 + (x & 0x3f);
}
T1 int64_t cf_bit_loop(uint64_t x) {
    int64_t r = 0;
    while (x) {
        r += (int64_t)(x & 0xf);
        x >>= 4;
    }
    return r;
}
