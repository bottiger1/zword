// Jumps into code behind values computed on the way.
#ifdef _MSC_VER
#define NI static __declspec(noinline)
#define EX extern "C" __declspec(dllexport)
extern "C" int _fltused = 0;  // no runtime
#else
#define NI static __attribute__((noinline))
#define EX extern "C" __attribute__((visibility("default")))
#endif
struct S { int id; unsigned n; short w; unsigned char b; float x; double d; unsigned t[8]; S *next; };
unsigned gu;
int gi;
float gf;
typedef int (*FN)(int, int);
NI int fi(int a, int b) { gi += a; return a * 3 + (b ^ 5) + gi; }
NI unsigned fu(unsigned a) { gu = gu * 5 + a; return gu >> 2; }
NI bool fb(const S *s, unsigned k) { return ((s->n ^ k) & 3) == 1; }
NI short fw(S *s, int k) { s->w = (short)(s->w + k); return s->w; }
NI float ff(float x, int k) { gf += 1.0f; return x * 0.5f + (float)(k & 15); }
NI unsigned *fp(S *s, unsigned k) { s->n += k; return &s->t[k & 7]; }
NI S *fs(S *s, unsigned k) { s->b = (unsigned char)(s->b + k); return s->next && (k & 1) ? s->next : s; }
NI void vo(S *s, unsigned k) { s->t[k & 7] += k; gu ^= k; }
FN gfn = fi;

EX unsigned into_the_middle(S *s, unsigned a, unsigned b) {
    unsigned first = 0, second = 0, kept = 0, scaled = 0, sum;
    if (fb(s, 134)) {
        first = *fp(s, gu);
        second = (unsigned)fi((int)gu, (int)first);
        if (fb(s, second)) goto middle;
        vo(s, a);
    }
    vo(s, second);
    kept = (unsigned)(int)fw(s, (int)b);
    scaled = (unsigned)(int)ff(s->x, s->id);
    if (kept == 1) goto last;
    s->t[3] = b ^ kept;
middle:
    vo(s, scaled);
    vo(s, second);
    fp(s, scaled);
last:
    s->t[6] = (unsigned)s->id - kept;
    sum = fu(s->n ^ kept);
    ff(s->x, (int)kept);
    fi((int)a, (int)first);
    return second * 3u + sum;
}

EX int out_of_a_loop(S *s, unsigned a, unsigned b) {
    unsigned first = 0, i = 0, scaled = 0, other = 0, last = 0;
    if ((gu & 2) == 0) {
        first = *fp(s, b);
        for (i = 0; i < (b & 7) + 1; i++) {
            if (b == 3) goto calls;
            if (fb(s, first)) goto calls;
            if (fb(s, 43)) goto end;
            vo(s, (unsigned)s->id);
        }
    } else {
        scaled = (unsigned)(int)ff(s->x, (int)a);
        if ((scaled & 4) != 0) goto calls;
        other = fs(s, first)->n;
    }
    if (other == 5) goto end;
    s->t[2] = gu * 3u + 197;
    s->t[5] = s->t[5] & scaled;
calls:
    last = (unsigned)gfn((int)s->n, 2);
    fu(i | (unsigned)gfn((int)last, 2));
end:
    vo(s, first);
    return (int)((unsigned)gfn((int)last, 2) ^ b);
}
