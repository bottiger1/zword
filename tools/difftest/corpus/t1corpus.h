/* Included by every corpus unit. `T1` starts the definition line of every
 * function the harness tests: it exports the function (a PE export, a kept
 * ELF symbol) and the harness reads its prototype from that line.
 *
 * Contract of a tested function: no undefined behaviour for any value of
 * its arguments. Pointer arguments point 4 KiB into an 8 KiB buffer, so
 * offsets from -4096 to 4095 bytes are in bounds; several pointers may
 * point into the same buffer. */
#ifndef T1CORPUS_H
#define T1CORPUS_H
#include <stdint.h>
#if defined(_WIN32)
#define T1 __declspec(dllexport)
#else
#define T1 __attribute__((used))
#endif
#define T1_NOINLINE __attribute__((noinline))
#endif
