// Functions whose exception handler data names cleanup and catch funclets.
#define EXPORT extern "C" __declspec(dllexport)

volatile int sink;

struct Guard {
    int value;
    __declspec(noinline) ~Guard();
};

__declspec(noinline) Guard::~Guard() { sink += value; }

__declspec(noinline) void may_throw(int n)
{
    if (n == 7)
        throw n;
    sink = n;
}

EXPORT int eh_cleanup(int n)
{
    Guard first{n};
    may_throw(n);
    Guard second{n + 1};
    may_throw(n + 2);
    return sink;
}

EXPORT int eh_catch(int n)
{
    try {
        may_throw(n);
    } catch (int caught) {
        return caught + 1;
    }
    return 0;
}

EXPORT int eh_both(int n)
{
    Guard outer{n};
    try {
        Guard inner{n + 3};
        may_throw(n);
    } catch (...) {
        sink = 0;
    }
    return sink;
}
