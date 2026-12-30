// Literals of one character or none whose end the program uses too, and an
// address that takes the place of a null pointer and is then compared.
#define OUT extern "C" __declspec(dllexport)
#define APART __declspec(noinline)

static volatile int sink;

struct Span {
    const char *from;
    const char *to;
    int id;
};
struct View {
    const char *text;
    unsigned long long size;
    const char *begin() const { return text; }
    const char *end() const { return text + size; }
};

APART int put(const char *text, int number) {
    int sum = number;
    while (*text) sum = sum * 31 + *text++;
    sink = sum;
    return sum;
}
// Counts no further than 1000, so that a wrong end is seen.
APART int between(const char *from, const char *to) {
    int sum = 0;
    for (int count = 0; from != to; ++from) {
        sum = sum * 37 + *from;
        if (++count > 1000) return -7;
    }
    sink = sum;
    return sum;
}
template <unsigned long long N> static const char *end_of(const char (&text)[N]) { return text + N; }

OUT int first(int n) { return put("first", n); }
OUT int view_ends(int n) {
    View view = {"|", 1};
    return between(view.begin(), view.end()) + n;
}
OUT int begin_and_end(int n) { return between("G", "G" + 1) + n; }
OUT int begin_and_behind(int n) { return between("H", end_of("H")) + n; }
OUT int ends_and_text(int n) {
    const char *text = "J";
    return between(text, text + 1) * 3 + put(text, n);
}
OUT int end_stored(Span *span, int n) {
    span->to = "S" + 1;
    return between("S", span->to) + n;
}
OUT const char *end_given_back(int n) {
    put("K", n);
    return "K" + 1;
}
OUT int end_compared(const char *text) {
    int sum = put("E", 1);
    return text < "E" + 1 ? sum : 3;
}
// No end of it is used.
OUT int no_end(int n) { return put("N", n) + 1; }

// The empty literal stands behind this one, whose end is meant below.
#define KEY "seven c"
OUT APART const char *first_of(const Span *span) {
    sink = span->id;
    const char *from = span->from;
    return from ? from : KEY;
}
OUT APART const char *last_of(const Span *span) {
    sink = span->id;
    const char *to = span->to;
    return to ? to : end_of(KEY);
}
OUT int walk(const Span *span) { return between(first_of(span), last_of(span)); }
OUT int empty(const Span *span, int n) {
    const char *from = span->from;
    sink = n;
    return put(from ? from : "", n) + 1;
}
OUT int walk_call(const Span *span) {
    const char *to = span->to;
    sink = 1;
    const char *end = to ? to : end_of(KEY);
    int sum = 0;
    for (const char *at = first_of(span); at != end; ++at) sum = sum * 37 + *at;
    return sum;
}
OUT int far_from(const Span *span, const char *from) {
    const char *to = span->to;
    sink = 1;
    return (int)((to ? to : end_of(KEY)) - from);
}
OUT int kept_end(Span *span, const char *to) {
    span->to = to ? to : end_of(KEY);
    return put("P", 1);
}
OUT int same_end(const Span *span, const char *to) {
    sink = 2;
    return (to ? to : end_of(KEY)) == span->to ? sink : 5;
}
// The same after a use that passes it: compared on the right with more behind
// it, stored behind an `if`, read before its start.
OUT int equal_chosen(const Span *span, const char *from) {
    const char *to = span->to ? span->to : end_of(KEY);
    int sum = put(to, 1);
    return from == to ? sum : 5;
}
OUT int equal_and(const Span *span, const char *from) {
    const char *to = span->to ? span->to : end_of(KEY);
    int sum = put(to, 1);
    if (from == to && span->id > 2) sum = put("wx", sum);
    return sum;
}
OUT int equal_or(const Span *span, const char *from) {
    const char *to = span->to ? span->to : end_of(KEY);
    int sum = put(to, 1);
    if (from != to || span->id > 2) sum = put("wx", sum);
    return sum;
}
OUT int stored_if(const Span *span, const char **out) {
    const char *to = span->to ? span->to : end_of(KEY);
    if (out) *out = to;
    return put(to, 1);
}
OUT int read_before(const Span *span) {
    const char *to = span->to ? span->to : end_of(KEY);
    int sum = put(to, 1);
    return to[-2] + sum;
}
