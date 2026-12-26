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

// The same of a virtual function, of a pointer to a function and of an
// enumeration as wide as the register.
struct Account {
    long long left;
    virtual long long sum(int of);
    virtual unsigned long long mark(int of);
};
enum class Grade : long long { none, best = 7 };
long long (*hook)(int of);
struct Hooks {
    long long (*sum)(int of);
} hooks;
long long Account::sum(int of) { return left - of; }
unsigned long long Account::mark(int of) { return left + of; }
ALONE Grade grade(int of) {
    spins = spins + of;
    return (Grade)(total * of);
}
API int account_above(Account *of, int by) { return (wide)of->sum(by) > 9; }
API int account_more(Account *of, int by) { return of->sum(by) > 9; }
API int account_mark(Account *of, int by) { return (long long)of->mark(by) > 9; }
API int hook_above(int of) { return (wide)hook(of) > 9; }
API int hook_more(int of) { return hook(of) > 9; }
API wide hooks_part(int of) { return (wide)hooks.sum(of) / 3; }
API int graded(int of) { return (wide)grade(of) > 5; }

// Two functions of one name, one of which returns a signed number.
struct Purse {
    long long left;
    virtual long long at(int of);
    virtual unsigned long long at(char of);
};
long long Purse::at(int of) { return left - of; }
unsigned long long Purse::at(char of) { return left + of; }
API int purse_above(Purse *of, int by) { return (wide)of->at(by) > 9; }
API int purse_more(Purse *of, int by) { return of->at(by) > 9; }
API int purse_part(Purse *of, char by) { return of->at(by) > 9; }
struct Loan {
    long long left;
    virtual long long due(int of);
    virtual int due(char of);
};
long long Loan::due(int of) { return left ^ of; }
int Loan::due(char of) { return (int)left ^ of; }
API int loan_due(Loan *of, char by) { return (int)((unsigned)of->due(by) + 100u); }
API int loan_sum(Loan *of, int by) { return (wide)of->due(by) + 1 > 9; }
