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

/* The program's own library, which is not built: its code is not read. */
IMPORT num one(num a);
IMPORT num two(num a, num b);
/* The C library's: one parameter. */
IMPORT num atoll(const char *text);
#define EACH(X)                                                              \
    X(then_import) X(then_pointer) X(then_seen) X(then_calls) X(then_ends)   \
    X(one_path) X(over_seen) X(over_known) X(tls) X(over_chain)              \
    X(over_address) X(over_moved) X(handles)
#define DECLARE(name) extern "C" num name(num a, num b);
EACH(DECLARE)
