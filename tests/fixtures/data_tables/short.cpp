// Texts and numbers of one to three characters that only a table points to:
// 65 stored in two bytes reads as the text "A". NUMBER changes what follows
// such a number, TEXT a short text, MOVED moves everything and changes
// nothing. Built by build.sh, with symbols and without.
#define API extern "C" __attribute__((visibility("default"), noinline))
struct Named {
    const char *label;
    const unsigned short *codes;
};
#ifdef NUMBER
static const unsigned short low[] = {65, 9};
#else
static const unsigned short low[] = {65, 7};
#endif
static const unsigned short high[] = {66, 8};
#ifdef TEXT
#define SHORT "us"
#else
#define SHORT "up"
#endif
static const Named named[] = {{"first", low}, {SHORT, high}, {"third", low}};
#ifdef MOVED
API const char *moved_text(int at) {
    static const char *const texts[] = {"moved one", "moved two", "moved three", "moved four", "moved five"};
    return texts[at];
}
#endif
API int count_named(const Named *rows, int count, int start) {
    for (int at = 0; at < count; at++)
        start = start * 3 + rows[at].codes[start & 1] + rows[at].label[0];
    return start;
}
API int use_named(int start) { return count_named(named, 3, start) + 1; }
