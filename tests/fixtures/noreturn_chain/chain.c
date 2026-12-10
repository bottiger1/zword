/* Calls that never return, several calls deep. Built by build.sh; see
 * README.md. Each `die_*` routine reaches the process exit only through
 * the routines below it, so proving that one of them does not return means
 * following the chain to its end. */

#ifdef _WIN32
#define EXPORT __declspec(dllexport)
__declspec(dllimport) __attribute__((noreturn)) void __stdcall ExitProcess(unsigned code);
#define END(code) ExitProcess(code)
#else
#define EXPORT __attribute__((visibility("default")))
__attribute__((noreturn)) void exit(int code);
#define END(code) exit(code)
#endif

#define NOINLINE __attribute__((noinline))
#define NORETURN __attribute__((noinline, noreturn))

volatile int last_code;
volatile const char *volatile last_message;
volatile __INTPTR_TYPE__ pool;

EXPORT NOINLINE int report(const char *message) {
    last_message = message;
    return last_code;
}

EXPORT NOINLINE void *allocate(unsigned long size) {
    pool = pool + (__INTPTR_TYPE__)size;
    return (void *)pool;
}

EXPORT NOINLINE int probe(int what) { return last_code - what; }

/* The routines are not static, so they stay in this order, each followed
 * by a function that returns: a routine whose last call is not known to
 * end does not run on into the next routine of the chain. */
NORETURN void leave(int code) {
    last_code = code;
    END(code);
}

EXPORT NOINLINE int filler_one(int value) { return value + last_code; }

NORETURN void die_message(const char *message) {
    report(message);
    leave(1);
}

EXPORT NOINLINE int filler_two(int value) { return value - last_code; }

NORETURN void die_memory(void) { die_message("out of memory"); }

EXPORT NOINLINE int filler_three(int value) { return value * last_code; }

NORETURN void die_deeper(int code) {
    last_code = code + 1;
    die_memory();
}

EXPORT NOINLINE int filler_four(int value) { return value ^ last_code; }

NORETURN void die_deepest(int code) {
    report("giving up");
    die_deeper(code);
}

EXPORT NOINLINE int filler_five(int value) { return value | last_code; }

/* The call to die_memory is the last instruction: the next function
 * follows it. */
EXPORT NOINLINE void *xallocate(unsigned long size) {
    void *block = allocate(size);
    if (block)
        return block;
    die_memory();
}

EXPORT NOINLINE int unrelated_next(void) { return report("unrelated"); }

/* A routine that leaves through a pointer it calls: nothing shows that it
 * does not return, only that its callers place nothing after the call. */
void (*volatile escape_hook)(void);

NORETURN void escape(void) {
    escape_hook();
    __builtin_unreachable();
}

EXPORT NOINLINE int filler_six(int value) { return value & last_code; }

EXPORT NOINLINE void *xallocate_or_escape(unsigned long size) {
    void *block = allocate(size);
    if (block)
        return block;
    escape();
}

EXPORT NOINLINE int unrelated_last(void) { return report("last"); }

/* The failure of the first probe is placed after the call that never
 * returns, so the code after the call is reached by a jump. */
EXPORT NOINLINE int configure(int what) {
    int first = probe(what);
    if (first < 0)
        goto failed;
    if (probe(first) == 0)
        return 0;
    die_deepest(first);
failed:
    report("first probe failed");
    return -1;
}

EXPORT NOINLINE int check_twice(int what) {
    if (probe(what) < 0)
        die_deepest(what);
    if (probe(what + 1) < 0)
        die_deeper(what);
    return probe(what + 2);
}

EXPORT int entry(int what) {
    return configure(what) + check_twice(what) + unrelated_next() + unrelated_last();
}
