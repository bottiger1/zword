/* Byte compares for the chars fixture (see README.md): bytes read through
   a pointer that a library prototype types `const char *`, compared with
   printable characters, and an integer compared with the same numbers. */

#if defined(_WIN32)
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif
#define NOINLINE __attribute__((noinline))

unsigned long strlen(const char *s);

/* Commas in a string. */
EXPORT NOINLINE int count_commas(const char *s) {
    unsigned long n = strlen(s);
    int k = 0;
    for (unsigned long i = 0; i < n; i++)
        if (s[i] == ',') k++;
    return k;
}

/* The kind of the first character: backslash, quote, space or other. */
EXPORT NOINLINE int classify(const char *s) {
    if (strlen(s) == 0) return -1;
    if (*s == '\\') return 1;
    if (*s == '\'') return 2;
    if (*s == ' ') return 3;
    if (*s == '(') return 4;
    return 0;
}

/* The same numbers on an integer that is no character. */
EXPORT NOINLINE int untyped(unsigned x) {
    if (x == 0x41) return 5;
    if (x == 0x5c) return 6;
    return 7;
}

EXPORT int entry(void) {
    return count_commas("a,b") + classify("x") + untyped(3);
}
