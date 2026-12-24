/* What the program itself calls as the text calls its values: `v1`, `v2`.. */
#define API __attribute__((visibility("default"), noinline))
struct v1 { int count; struct v1 *next; };
union v2 { int whole; float real; };
enum mode { v4 = 3, idle = 9 };
struct v1 root;
int seen;
int v5 = 5;
API int work(int n) { return n * 5 - 3; }
__attribute__((visibility("hidden"), noinline)) int v3(int n) { return n + 1; }
API struct v1 *get(int n) { return n > 2 ? &root : root.next; }
API enum mode mode_of(int n) { return n; }

/* A function called as the third value. */
API int function(int a) {
    int first = v3(a);
    int second = work(first);
    int third = work(second);
    seen = third;
    return first * second - third;
}
/* A structure called as the first value. */
API int structure(int a) {
    int alpha = work(a);
    struct v1 *item = get(alpha);
    item->count = alpha;
    return item->next->count + alpha;
}
/* A union called as the second value. */
API int variant(int a) {
    int alpha = work(a);
    int beta = work(alpha);
    union v2 *place = (union v2 *)get(a);
    place->whole = beta;
    return alpha * beta + (place + 1)->whole;
}
/* An enumerator called as the fourth value. */
API int enumerator(int a) {
    int one = work(a);
    int two = work(one);
    int three = work(two);
    enum mode chosen = mode_of(three);
    seen = chosen;
    if (chosen == v4) return one;
    return one * two * three + chosen;
}
/* A global called as the fifth value. */
API int global(int a) {
    int one = work(a);
    int two = work(one);
    int three = work(two);
    int four = work(three);
    int five = work(four);
    seen = five + v5;
    return one * two * three * four * five;
}
