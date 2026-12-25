// Functions that small numbers tell apart, which prove nothing, and that the
// place of the call in their caller does. The caller is marked itself:
// the diff does not prove that two texts which lie together are the same. The
// next release (-DNEXT) changes a third function.
#ifdef _MSC_VER
#define KEEP extern "C" __declspec(noinline) __declspec(dllexport)
#define HELD extern "C" __declspec(dllexport)
#else
#define KEEP extern "C" __attribute__((noipa, visibility("hidden")))
#define HELD extern "C" __attribute__((visibility("default")))
#endif

struct shelf { int width, books[8]; };

KEEP int sweep(shelf *s, int by) {
    int sum = by;
    for (int i = 0; i < 8; i++) sum = sum * 31 + s->books[i];
#ifdef NEXT
    if (sum < 0) sum = by - sum;
#endif
    return sum;
}

#define COUNT(name, by)                                                        \
    KEEP int count_##name(shelf *s, int from) {                                \
        int sum = 0;                                                           \
        for (int i = from; i < s->width; i++) sum += s->books[i & 7] / (i + by); \
        return sum;                                                            \
    }
COUNT(torn, 6) COUNT(lost, 9)
HELD int mend(shelf *s, const char **out) {
    out[0] = "a shelf that is mended";
    out[1] = "a shelf that was torn";
    return count_torn(s, 3) * 5 - count_lost(s, sweep(s, 4));
}
