#ifdef _MSC_VER
#define API __declspec(dllexport) __declspec(noinline)
#define DATA __declspec(dllexport)
#define UNLIKELY(x) (x)
#else
#define API __attribute__((noinline, noipa, visibility("default")))
#define DATA __attribute__((visibility("default")))
#define UNLIKELY(x) __builtin_expect(!!(x), 0)
#endif
struct item { struct item *next; int key, a, n; };
API int probe(int x);
API void sink(int x);
