#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
#else
#define NOINLINE __attribute__((noinline))
#endif
#ifdef _WIN32
#define API extern "C" __declspec(dllexport) NOINLINE
#else
#define API extern "C" __attribute__((visibility("default"))) NOINLINE
#endif

struct Failure {
    int code;
};
extern volatile int last;
struct Guard {
    ~Guard();
};

// callees.cpp. None is declared not to return, so a caller has code after each call.
void fail(int code);
void fail_twice(int code);
void quit(int code);
void fail_guarded(int code);
void fail_if(int code);
int caught(int code);
int caught_forward(int code);
int caught_call(int code);
int caught_call_forward(int code);
#ifdef _WIN32
void fail_runtime(int code);
void raise_continuable(int code);
void raise_other(int code);
void kill(void *process);
#endif
