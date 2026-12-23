// A library in two releases, for what many functions gained or lost alike.
extern "C" {
int trace(const char *name);
int trace_done(int token);
void use(const char *text, int number);

// Release 1 reaches it through the global offset table, release 2 directly.
#if LEVEL == 2
__attribute__((visibility("hidden")))
#endif
int limit = 40;
}

// LEVEL 2 drops the scope that all the instances had.
template <int N> __attribute__((noinline)) int find(int from) {
#if LEVEL == 1
    int token = trace("find");
#endif
    int found = from;
    for (int at = 0; at < N; ++at)
        found = found * 3 + at / (from + 1);
#if LEVEL == 1
    trace_done(token);
#endif
    return found;
}

extern "C" {
int find_five(int from) { return find<5>(from); }
int find_six(int from) { return find<6>(from); }
int find_seven(int from) { return find<7>(from); }
int find_below(int from) {
#if LEVEL == 1
    int token = trace("find");
#endif
    int found = from < limit ? from : limit;
#if LEVEL == 1
    trace_done(token);
#endif
    return found;
}
// Another function without a name in the stripped libraries.
static __attribute__((noinline)) int step(int from) { return trace("step") / (from + 3); }
static __attribute__((noinline)) int leap(int from) { return trace_done(from * from) ^ 91; }
int step_and_leap(int from) { return step(from) * leap(from); }
int walk(int from) { return (LEVEL == 1 ? step(from) : leap(from)) + 17; }
int climb(int from) { return (LEVEL == 1 ? step(from + 1) : leap(from + 1)) * 3; }
// Another edit.
void told(int number) { use(LEVEL == 1 ? "old" : "new", number); }
// Nothing but how the name is bound.
int limit_of(int number) { return number * limit; }
// Neither a call, a text nor a name.
int scaled(int number) { return number / (LEVEL == 1 ? 7 : 11); }

// gcc splits the long half off as a part of its own (.part.0), which the
// short half and its callers go to; only the long half changes.
int split(int *numbers, int count) {
    if (__builtin_expect(numbers == 0, 1))
        return 0;
    int sum = 0;
    for (int at = 0; at < count; ++at) {
        use("number", numbers[at]);
        sum += numbers[at] * (LEVEL == 1 ? 3 : 5);
        numbers[at] = trace("again") + sum;
    }
    use("sum", sum);
    for (int at = 1; at < count; ++at)
        use("step", trace_done(numbers[at] - numbers[at - 1]) + trace("step"));
    trace_done(sum / count);
    return sum;
}
int split_one(int *numbers) { return split(numbers, 8) + 1; }
int split_two(int *numbers) { return split(numbers, 9) * split(numbers + 9, 3); }
}
