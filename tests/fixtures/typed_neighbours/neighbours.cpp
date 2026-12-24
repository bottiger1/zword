// Global arrays read by an index nothing bounds, with other globals right
// before and behind them: one image for each `CASE`. See README.md.
#include <stddef.h>
#include <stdint.h>
#ifdef _MSC_VER
#define NOINLINE __declspec(noinline)
extern "C" int _fltused = 0;
#define HIDDEN
#else
#define NOINLINE __attribute__((noipa))
#define HIDDEN __attribute__((visibility("hidden")))
#endif
#define API extern "C" NOINLINE

struct Task { int serial; int state; const char *title; };
struct Pair { int left; int right; };
struct Range { int first; int last; int64_t weight; };

#if CASE == 1
// Numbers read in steps as large as a `Task`: `g_grid[r * 4 - 64]` would be
// the first of `g_tasks`.
HIDDEN float g_grid[16] = {1};
HIDDEN Task g_tasks[6] = {{1}};
API void row(size_t r, float *o) { o[0] = g_grid[r * 4]; o[1] = g_grid[r * 4 + 1]; }
API void row_loop(size_t r, float *o) { for (size_t c = 0; c < 4; c++) o[c] = g_grid[r * 4 + c]; }
API void set_row(size_t r, float v) { g_grid[r * 4] = v; }
API void row_before(size_t r, float *o) { o[0] = g_grid[r * 4 - 4]; }
API void row_behind(size_t r, float *o) { o[0] = g_grid[r * 4 + 4]; }
#elif CASE == 2
// Every second of three `int`s: less than two elements of `g_pairs`.
HIDDEN int g_three[3] = {1, 2, 3};
HIDDEN Pair g_pairs[6] = {{1}};
API void third(size_t i, int *o) { o[0] = g_three[i * 2]; }
API void set_third(size_t i, int v) { g_three[i * 2] = v; }
API void third_from_end(size_t n, size_t i, int *o) { o[0] = g_three[(n - 1 - i) * 2]; }
API int left(size_t i) { return g_pairs[i].left; }
#elif CASE == 3
// One element of the same size.
HIDDEN Range g_range[1] = {{1}};
HIDDEN Task g_tasks[6] = {{1}};
API int range_last(size_t r) { return g_range[r].last; }
API int range_last_before(size_t r) { return g_range[r - 1].last; }
#elif CASE == 4
// Without debug information: only its name is known.
extern "C" float g_plain[16];
HIDDEN Task g_tasks[6] = {{1}};
API void plain(size_t r, float *o) { o[0] = g_plain[r * 4]; }
#elif CASE == 5
// Numbers alone before and behind; the array is longer than what is looked
// at behind one.
HIDDEN int g_count = 1;
HIDDEN Task g_tasks[2000] = {{1}};
HIDDEN int64_t g_total = 2;
API int count(void) { return ++g_count + (int)++g_total; }
#endif

#if CASE != 2
API int serial(size_t i) { return g_tasks[i].serial; }
API int state(size_t i) { return g_tasks[i].state; }
API const char *title(int i) { return g_tasks[i].title; }
API int state_before(size_t i) { return g_tasks[i - 1].state; }
API int state_behind(size_t i) { return g_tasks[i + 1].state; }
API int state_from_end(size_t n, size_t i) { return g_tasks[n - 1 - i].state; }
#endif
