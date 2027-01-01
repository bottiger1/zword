/* Functions called through variables that lie in front of a table. EDIT changes
 * one entry of the table: what the calls and tail calls read stays as it is,
 * and only reader() finds another number. */
#ifdef _WIN32
#define X __declspec(dllexport)
#else
#define X __attribute__((visibility("default")))
#endif
#ifndef EDIT
#define EDIT 0
#endif
typedef int (*hook)(int);
static struct {
    hook first, second;
    int table[24];
} state = {0, 0, {9, 8, 7, 6, 5, 4, 3, 2, 1, 2, 3, 4, 5, 6, 7, 8, 9, 8, 7, 6, EDIT ? 50 : 5, 4, 3, 2}};
X void set_first(hook to) { state.first = to; }
X void set_second(hook to) { state.second = to; }
X int call_first(int i) { return state.first(i) + 1; }
X int tail_first(int i) { return state.first(i * 3); }
X int call_second(int i) { return state.second(i) * 7; }
X int tail_second(int i) { return state.second(i - 9); }
X int reader(unsigned i) { return state.table[i % 24]; }
