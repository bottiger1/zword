// Two static initialisers that must not be believed. ESCAPED: another image
// gets the table's address after the stores, so it may have changed them.
// BRANCHED: whether the stores are reached depends on another image. Built
// by build.sh.
#define API extern "C" __attribute__((visibility("default"), noinline))
extern "C" int outside(int at);
struct Setting {
    const char *key;
    int kind;
    int limit;
    Setting(const char *key, int kind, int limit) : key(key), kind(kind), limit(limit) {}
};
extern "C" int adopt(Setting *rows, int count);
#ifdef BRANCHED
extern "C" void report(int code);
struct Check {
    Check() {
        if (outside(2))
            report(3);
    }
};
static Check check;
#endif
static Setting rows[] = {Setting("alpha", 1, 41), Setting("bravo", 2, 42), Setting("charlie", 3, 43)};
#ifndef BRANCHED
static int adopted = adopt(rows, 3);
API int adopted_rows() { return adopted; }
#endif
API int use_rows() { return adopt(rows, 3) + 1; }
