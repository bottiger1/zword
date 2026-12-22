#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#define EXPORT extern "C" __declspec(dllexport)
#define IMPORT extern "C" __declspec(dllimport)
#else
#define NOINLINE __attribute__((noinline))
#define EXPORT extern "C" __attribute__((visibility("default")))
#define IMPORT extern "C"
#endif
typedef long long num;

struct object {
    num (**slots)(object *, num);
};

/* Not in this file: its code is not read. */
IMPORT num outside(num a, num b);
/* Not in this file either, but the C library declares it: one parameter. */
IMPORT num atoll(const char *text);
/* The program's own library exports this one: the name is in the C library
 * too (`double nan(const char *)`), with one parameter. */
IMPORT num nan(const char *text, num b);
/* Each function passes `b` on or not by the way it ends. The callers are
 * compiled apart from them and set both registers. */
#define EACH(X)                                                              \
    X(returns) X(switches) X(traps) X(jumps_read) X(sets_other)              \
    X(jumps_import) X(jumps_pointer) X(jumps_slot) X(jumps_read_on)          \
    X(calls_import) X(calls_pointer) X(calls_twice) X(reads_after)          \
    X(jumps_known) X(calls_known) X(jumps_own) X(calls_own)
#define DECLARE(name) extern "C" num name(num a, num b);
EACH(DECLARE)
