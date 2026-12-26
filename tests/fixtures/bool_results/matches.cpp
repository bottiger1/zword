// Functions returning `bool` after calls that return a number, for
// tests/bool_results.rs; built by build.sh. MSVC sets AL alone (`xor al, al`),
// and what the call left in the rest of RAX is no part of the result.
#define API extern "C" __declspec(dllexport)
#define NOINLINE __declspec(noinline)

struct Rule {
    float least, most;
    bool ranged, exact;
};

extern "C" int _fltused = 0;

NOINLINE double number(const char *text) {
    double out = 0;
    while (*text)
        out = out * 10.0 + (*text++ - '0');
    return out;
}

NOINLINE int order(const char *a, const char *b) {
    while (*a && *a == *b)
        a++, b++;
    return *a - *b;
}

API bool matches(const Rule *rule, const char *text, const char *wanted) {
    if (!*text)
        return false;
    float value = (float)number(text);
    if (rule->ranged && value < rule->least)
        return false;
    if (rule->exact) {
        if (value != (float)number(wanted))
            return false;
        return true;
    }
    if (order(text, wanted) == 0)
        return false;
    return number(wanted) == 3.0;
}

// All of RAX is this one's result: the number does not hide what is read.
API long long keeps(const char *text, long long *out) {
    double value = number(text);
    if (value != 1.0)
        return order(text, "a");
    *out = 2;
    return (long long)value;
}
