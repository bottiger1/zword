#ifdef _MSC_VER
#define API extern "C" __declspec(dllexport) __declspec(noinline)
#else
#define API extern "C" __attribute__((visibility("default"))) __attribute__((noinline))
#endif
extern volatile int last;
int fill(volatile char *place);
int fill_forward(volatile char *place);
void spin(volatile char *place);
