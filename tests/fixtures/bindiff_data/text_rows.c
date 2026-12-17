/* Builds of a library whose arrays of fixed-width strings are read by
 * index: each row is text and a NUL, padded with zeros, back to back with
 * the next row, and code takes rows by address too. tr_rows lies alone in
 * a read-only section of its own, whose end ends its last row's zeros;
 * tr_short is a table of 4-byte rows in the default read-only section.
 *   EDIT_base: the base build.
 *   EDIT_mid:  the third row of each changes; no code does. */
#ifdef _MSC_VER
#define EXPORT __declspec(dllexport) __declspec(noinline)
#pragma const_seg(".trrows")
#define SECTION
#else
#define EXPORT __attribute__((noinline))
#define SECTION __attribute__((section(".trrows")))
#endif
#ifdef EDIT_mid
#define ROW "X"
#define SHORT "Rqs"
#else
#define ROW "C"
#define SHORT "Rcs"
#endif
SECTION static const char tr_rows[4][8] = {"A", "B", ROW, "D"};
#ifdef _MSC_VER
#pragma const_seg()
#endif
static const char tr_short[4][4] = {"Ras", "Rbs", SHORT, "Rds"};

EXPORT const char *tr_name(int i) { return tr_rows[i & 3]; }
EXPORT const char *tr_one(void) { return tr_rows[1]; }
EXPORT const char *tr_two(void) { return tr_rows[2]; }
EXPORT const char *tr_three(void) { return tr_rows[3]; }
EXPORT const char *tr_pick(int i) { return tr_short[i & 3]; }
EXPORT const char *tr_s1(void) { return tr_short[1]; }
EXPORT const char *tr_s2(void) { return tr_short[2]; }
EXPORT const char *tr_s3(void) { return tr_short[3]; }
