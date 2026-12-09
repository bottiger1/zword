/* Variable names from evidence: library prototypes, well-known call
   results and counted loops. Built by build.sh; never run. */
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <windows.h>
#define EXPORT __declspec(dllexport)
#else
#include <fcntl.h>
#include <unistd.h>
#define EXPORT __attribute__((visibility("default")))
#endif

#ifdef _WIN32
EXPORT long load(const char *path, char *out, unsigned long cap) {
    HANDLE file = CreateFileA(path, GENERIC_READ, 0, 0, OPEN_EXISTING, 0, 0);
    if (file == INVALID_HANDLE_VALUE)
        return -1;
    DWORD got = 0;
    if (!ReadFile(file, out, cap, &got, 0))
        got = 0;
    CloseHandle(file);
    return (long)got;
}
#else
EXPORT long load(const char *path, char *out, unsigned long cap) {
    int fd = open(path, O_RDONLY);
    if (fd < 0)
        return -1;
    long got = read(fd, out, cap);
    close(fd);
    return got;
}
#endif

EXPORT char *copy(const char *text) {
    size_t len = strlen(text);
    char *mem = malloc(len + 1);
    if (mem)
        memcpy(mem, text, len + 1);
    return mem;
}

EXPORT long sum(const long *values, long count) {
    long total = 0;
    for (long i = 0; i < count; i++)
        total += values[i];
    return total;
}

EXPORT long grid(const long *cells, long rows, long cols) {
    long total = 0;
    for (long i = 0; i < rows; i++)
        for (long j = 0; j < cols; j++)
            total += cells[i * cols + j] * j;
    return total;
}
