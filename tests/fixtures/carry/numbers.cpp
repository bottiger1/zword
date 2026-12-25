// Functions whose code, callees and callers show another function to be
// theirs at the next release (-DNEXT). Only the exported ones have a name in
// the files; where the others are is in numbers.txt.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <utility>
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport)
#else
#define NI __attribute__((noinline))
#define EX extern "C" __attribute__((visibility("default")))
#endif

// 1. A callback that nobody calls is gone, and a new one has the same code.
// Another function takes the address.
struct Audio { int rate, channels; void *buffer; void (*done)(void *); };
struct Net { int port, open; void *packet; void (*done)(void *); };
#ifndef NEXT
NI static void audio_release(void *p) { Audio *a = (Audio *)p; if (a->buffer) free(a->buffer); a->buffer = 0; a->channels = 0; }
EX void audio_init(Audio *a) { puts("audio device opened"); a->done = audio_release; }
EX void net_init(Net *n) { puts("net socket opened"); n->port = 80; }
#else
NI static void net_drop(void *p) { Net *a = (Net *)p; if (a->packet) free(a->packet); a->packet = 0; a->open = 0; }
EX void audio_init(Audio *a) { puts("audio device opened"); a->rate = 44100; }
EX void net_init(Net *n) { puts("net socket opened"); n->port = 80; n->done = net_drop; }
#endif


// 2. A size decides whether a copy is written out or calls memcpy.
#ifdef _MSC_VER
enum { SMALL = 120, STEP = 32 };
#else
enum { SMALL = 8000, STEP = 400 };
#endif
struct Head { int id, at;
#ifdef NEXT
  char tag[STEP];
#endif
};
struct Tick : Head { char data[SMALL - 8]; };
struct Shot : Head {
#ifndef NEXT
  char data[SMALL + STEP - 8];
#else
  char data[24];
#endif
};
int stored;
NI static void copy_tick(void *d, const void *s) { stored++; *(Tick *)d = *(const Tick *)s; }
NI static void copy_shot(void *d, const void *s) { stored++; *(Shot *)d = *(const Shot *)s; }
EX void store(int kind, void *d, const void *s) { if (kind == 1) copy_tick(d, s); else if (kind == 2) copy_shot(d, s); stored |= 1; }

// 3. A number decides how many calls there are.
#ifdef NEXT
enum { LANES = 15 };
#else
enum { LANES = 10 };
#endif
NI static void step(int *p, int at) { stored += p[at] * at; }
template <int... I> static void all(int *p, std::integer_sequence<int, I...>) { (step(p, I), ...); }
NI static void flush_pairs(int *p) { all(p, std::make_integer_sequence<int, LANES * 2>()); }
NI static void flush_triples(int *p) { all(p, std::make_integer_sequence<int, LANES * 3>()); }
EX void flush(int kind, int *p) { if (kind == 1) flush_pairs(p); else if (kind == 2) flush_triples(p); stored |= 2; }

// 4. Two functions the compiler folds in OLD only.
struct Actor {
#ifdef NEXT
  int flags;
#endif
  int a, b, score; };
struct Block { int x, y, depth; };
NI static int actor_score(Actor *a, int k) { return a->score * k + 7; }
NI static int block_depth(Block *a, int k) { return a->depth * k + 7; }
EX int use_block(Block *b) { return block_depth(b, 3) ^ 5; }
EX int best(Actor *a, Actor *b) { return actor_score(a, 1) + a->b > actor_score(b, 1) + b->b; }
EX int rank(Actor *a, int n) { int s = 0; for (int i = 0; i < n; i++) s += actor_score(a + i, i); return s; }
EX int win(Actor *a) { return actor_score(a, 9) > 100 && a->a; }
EX int lose(Actor *a) { return actor_score(a, 2) < 10 || !a->a; }
