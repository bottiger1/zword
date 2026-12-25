/* One program at two releases (-DNEXT is the second), for carrying the
   annotations of the first to the second. */
#ifdef _MSC_VER
#define KEEP __declspec(noinline) __declspec(dllexport)
#else
/* Global in the file, and called without the PLT. */
#define KEEP __attribute__((noipa, visibility("protected")))
#endif

struct box {
    int width;
    int height;
#ifdef NEXT
    int depth;
#endif
    int weight;
    int limit;
};

int counter;
int table[16];

#ifdef NEXT
/* Moves all that follows it. */
KEEP int added(int a, int b) {
    int sum = 0;
    for (int i = a; i < b; i += 7) sum ^= i * 1021;
    return sum + 77;
}
#endif

/* The same code and references in both, at another address. */
KEEP int moved(int a, int b) {
    int sum = counter;
    for (int i = 0; i < a; i++) sum += table[(i * b) & 15];
    counter = sum;
    return sum - b;
}

KEEP int changed(int a, int b) {
    int out = a * 31 + b;
    for (int i = 0; i < b; i++) out = (out << 3) ^ (a + i);
#ifdef NEXT
    if (out < 0) out = -out - 5;
#endif
    return out + 9;
}

/* Two functions with one code: nothing but their order tells them apart. */
KEEP int twin_first(int a) { return a * 113 + 59; }
KEEP int twin_second(int a) { return a * 113 + 59; }

/* Of these two the second release has the last alone. */
#ifndef NEXT
KEEP int lone_first(int a) { return (a ^ 0x1234) * 19; }
#endif
KEEP int lone_second(int a) { return (a ^ 0x1234) * 19; }

/* The same code, told apart by what each refers to. */
KEEP const char *text_first(void) { return "the first text"; }
KEEP const char *text_second(void) { return "the second text"; }

#ifndef NEXT
KEEP int removed(int a, int b) {
    int best = 0x7fff;
    while (a > b) { best = (best >> 1) | (a & 3); a -= 11; }
    return best;
}
#endif

/* The members past the new one moved. */
KEEP int box_weight(struct box *p, int by) {
    p->weight += by;
    if (p->weight > p->limit) p->weight = p->limit;
    return p->weight;
}

/* Uses the structure, but none of its moved members. */
KEEP int box_area(struct box *p) { return p->width * p->height; }

/* Holds the functions in the image. */
#ifndef _MSC_VER
__attribute__((visibility("default")))
#else
__declspec(dllexport)
#endif
int entry(struct box *p, int a, int b) {
    int out = changed(a, b);
    out += twin_first(a) - lone_second(b);
    out ^= twin_second(b);
#ifdef NEXT
    out += added(a, b);
#else
    out += removed(a, b) + lone_first(a);
#endif
    return out + box_weight(p, a);
}

/* Nothing calls it, and no size or place gives its number: it tells what it
   calls. */
#ifdef _MSC_VER
__declspec(dllexport)
#endif
unsigned stays(struct box *p, int a, int b) {
    unsigned out = moved(a, b) + box_area(p);
    out += text_first()[a & 7] + text_second()[b & 7];
    return out * 0x9e3779b1u;
}
