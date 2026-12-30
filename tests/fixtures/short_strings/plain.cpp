// Compiled without debug information: no symbol names `marks`.
int between(const char *from, const char *to);
int put(const char *text, int number);
#define OUT extern "C" __declspec(dllexport)

OUT int plain_first(int n) { return put("plain", n) + 1; }
static const char marks[4] = {'w', 'x', 'y', 'z'};
OUT int plain_end(int n) { return between(marks, marks + 4) + n; }
OUT int plain_behind(int n) { return put("Z", n) + 1; }
