// A string chosen by whether a pointer is null: cl negates the pointer in
// the register of the second argument to set the carry, and nothing of that
// is passed to a callee with one parameter.
typedef unsigned long long u64;
typedef unsigned u32;
struct source {
    const char *name;
    const char *text;
    const unsigned char *raw;
    int count;
};
u32 seen;
u64 total;

__declspec(noinline) static void one(u32 low) { seen ^= low & 3; }
__declspec(noinline) static void read(const char *text, int times) { total += text[0] * times; }
__declspec(noinline) static void both(u32 low, u64 back) {
    seen ^= low & 3;
    total += back >> 3;
}

// The register is left over: `one` takes the low half of the address alone.
extern "C" __declspec(dllexport) const char *left(source *s, int least) {
    const char *first = "a";
    if (s->count > least)
        first = "none";
    s->text = first;
    read(first, 3);
    const char *text = (const char *)s->raw;
    if (s->raw)
        text = "high";
    one((u32)(u64)text);
    s->text = text;
    return s->name;
}

// Here the callee takes the negated address.
extern "C" __declspec(dllexport) const char *passed(source *s, int least) {
    const char *first = "a";
    if (s->count > least)
        first = "none";
    s->text = first;
    read(first, 3);
    const char *text = (const char *)s->raw;
    if (s->raw)
        text = "high";
    both((u32)(u64)text, 0 - (u64)s->raw);
    s->text = text;
    return s->name;
}
