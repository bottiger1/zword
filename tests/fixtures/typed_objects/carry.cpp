// Compares of a call's result by the carry flag: of all of `rax`, without a
// sign, though `balance` returns a signed number.
#ifdef _MSC_VER
#define ALONE __declspec(noinline)
#define API extern "C" __declspec(dllexport)
#else
#define ALONE __attribute__((noipa))
#define API extern "C" __attribute__((visibility("default")))
#endif
typedef unsigned long long wide;
long long total;
volatile int spins;
ALONE long long balance(int of) {
    spins = spins + of;
    return total * 3 - of;
}
// neg rax; sbb: -1 where the balance is not 0, also below it.
API int settled_mask(int of) { return -(balance(of) != 0); }
API int above(int of, int more) { return more + ((wide)balance(of) > 9); }
API int within(int of) { return (wide)(balance(of) - 3) <= 6 ? 7 : 3; }
API int in_debt(int of) { return balance(of) < 0 ? 7 : 3; }
API int few(int of) { return balance(of) <= 9 ? 7 : 3; }
