#if defined(_MSC_VER)
#define API __declspec(dllexport) __declspec(noinline)
#define DATA __declspec(dllexport)
#else
#define API __attribute__((noinline, visibility("default")))
#define DATA __attribute__((visibility("default")))
#endif
#ifdef __cplusplus
extern "C" {
#endif
API void sink(int value);
API int probe(int value);
#ifdef __cplusplus
}
#endif
