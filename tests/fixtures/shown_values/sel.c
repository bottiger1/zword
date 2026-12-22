/* Switches through a jump table whose compiled code loads the table entry
   into the register that held the selector, and code that reads an object
   once and uses the value more than once. `u64` is 64 bits on both. */
typedef unsigned long long u64;
typedef unsigned int u32;
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define API NI __declspec(dllexport)
#else
#define NI __attribute__((noinline))
#define API NI
#endif
int _fltused;
int state;
volatile int flag;

API u64 mix(u64 q, u64 *p) { p[0] = p[0] * 3 + q; return p[0] >> 5; }
API u32 hash(u64 q) { return (u32)(q * 2654435761u) >> 30; }

/* The default arm's call is entered with the selector, less 3, in RAX. */
API u64 bytes(u64 a, u32 b, u64 *p) {
    u64 x = a, y = b, s = p[1], c = (unsigned char)s;
    switch (c) {
    case 3: s += b; x += c * 3; break;
    case 9:
    case 10: y ^= x + 69; x += c * 8; break;
    case 6:
    case 11: s += x; break;
    case 15: p[2] += x; break;
    default: x += mix(b, p);
    }
    p[1] = x;
    return x * 7 + y + s;
}

/* A call behind the switch reads what the registers were left with. */
API u64 pick(u64 a, u32 b, u64 *p, double d) {
    u64 x = a, y = b; double e = d * 0.5;
    p[2] = y;
    if ((((p[2] & 7) >= 4 || !hash(p[1] + 1) || ((int)y > 1 && (mix(p[2], p) & 3)))
         && (hash(p[3] + 9) || (y & 3) < 4))) {
        p[2] += x & 15;
        goto out;
    }
    y ^= p[2] + 34;
    x = x * 3 + a;
    switch (p[2] & 15) {
    case 2: y += hash(a); break;
    case 6: p[2] += (u32)y; /* falls through */
    case 10: y ^= p[1] + 97; /* falls through */
    case 4: p[3] += a; break;
    case 12: y ^= (x & 15) + 94; break;
    default: x += mix(35, p);
    }
    p[1] = x;
    return x * 7 + y + (u64)(e < 1.0);
out:
    p[2] += x & 15;
    y ^= p[2] + 37;
    return p[2] ^ x;
}

/* The loop reads `flag` once a pass, and the call uses what it read. */
API int polls(int n) {
    int seen, rounds = 0;
    while ((seen = flag) != n) {
        rounds += (int)hash((u64)(seen & 0xff));
    }
    return rounds;
}

/* One read of an ordinary global and of a field, two uses. */
API int uses(int *p, int n) {
    int v = state;
    if (v != 1) v += n;
    else v = p[2] == 0x5c || p[2] == 0x2f;
    return v;
}
API int field(volatile int *p) {
    int v = p[2];
    if (v == 0x5c || v == 0x2f) return 1;
    return v;
}
