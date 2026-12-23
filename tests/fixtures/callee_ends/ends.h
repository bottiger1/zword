#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#define EXPORT extern "C" __declspec(dllexport)
#define UNREACHABLE __assume(0)
#else
#define NOINLINE __attribute__((noinline))
#define EXPORT extern "C" __attribute__((visibility("default")))
#define UNREACHABLE __builtin_unreachable()
#endif
typedef long long num;

/* The callers are compiled apart from these and set both registers. */
#define EACH(X) X(over_end) X(over_stop) X(after_loss)
#define DECLARE(name) extern "C" num name(num a, num b);
EACH(DECLARE)
