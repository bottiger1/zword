// Variables whose place in the next release (-DNEXT) only the code that uses
// them shows. Where each is comes from the symbols before strip, and from the
// map file of the DLL (globals.txt). In the order of the cases; the last one
// (-DNAMED) is a library of its own.
#ifdef _MSC_VER
#define NI __declspec(noinline)
#define EX extern "C" __declspec(dllexport)
#define VAR extern "C" __declspec(dllexport) volatile int
#else
#define NI __attribute__((noinline))
#define EX extern "C" __attribute__((visibility("default")))
#define VAR extern "C" __attribute__((visibility("default"))) volatile int
#endif
#ifdef NEXT
#define V(old, next) next
#else
#define V(old, next) old
#endif

// What a new release adds before all others moves them.
#ifdef NEXT
static volatile int fresh[6] = {9, 8, 7, 6, 5, 4};
EX int refresh(int i) { fresh[i & 3] = i * 77; return fresh[(i + 1) & 3] ^ 0x5a5a; }
#endif

#ifndef NAMED
// 1. Written and read by functions that stay as they are.
static volatile int plain_level = 11;
EX void set_level(int to) { plain_level = to * 3 + 1; }
EX int level_of(int by) { return plain_level * by - 5; }

// 2. One variable becomes two.
static volatile int split_limit = 12;
#ifdef NEXT
static volatile int split_other = 13;
#endif
EX void limit_in(int to) { split_limit = to ^ 0x1234; }
EX void limit_out(int to) { V(split_limit, split_other) = to ^ 0x4321; }

// 3. Two become one.
static volatile int join_left = 14;
#ifndef NEXT
static volatile int join_right = 15;
#endif
EX void left_in(int to) { join_left = to + 0x777; }
EX void right_in(int to) { V(join_right, join_left) = to + 0x888; }

// 4. Two functions exchange theirs.
static volatile int swap_first = 16;
static volatile int swap_second = 16;
EX int first_out(int by) { return V(swap_first, swap_second) % (by | 3); }
EX int second_out(int by) { return V(swap_second, swap_first) / (by | 5); }
EX void first_in(int to) { V(swap_first, swap_second) = to * 13 + 6; }
EX void second_in(int to) { V(swap_second, swap_first) = to * 7 - 9; }

// 5. Only an index reaches it.
static volatile int index_table[8] = {1, 2, 3, 4, 5, 6, 7, 8};
EX int pick(int i) { return index_table[i & 7] - 0x99; }

// 6. A member is new.
struct Panel {
  int wide, high;
#ifdef NEXT
  int deep;
#endif
  int tone, tint;
};
static volatile Panel grown_panel = {21, 22, 23};
EX int panel_wide() { return grown_panel.wide * 9; }
EX int panel_tone() { return grown_panel.tone * 10; }

// 7. Nobody uses it any more.
static volatile int gone_count = 31;
#ifndef NEXT
EX int counted() { return gone_count ^ 0x7f; }
#else
EX int counted() { return 0x7f; }
#endif

// 8. A function changes what it does, and with it the one it uses.
static volatile int moved_mark = 51;
EX int mark_of(int by) {
#ifdef NEXT
  if (by > 1000) return -by;
#endif
  return moved_mark * by + 0x444;
}

// 9. The tables of two classes; the second one has a new function in front.
struct Lamp { virtual int glow(int); virtual int fade(int); int heat; };
struct Horn {
#ifdef NEXT
  virtual int tune(int);
#endif
  virtual int blow(int);
  virtual int rest(int);
  int loud;
};
int Lamp::glow(int by) { return heat * by; }
int Lamp::fade(int by) { return heat - by * 7; }
#ifdef NEXT
int Horn::tune(int by) { return loud ^ by; }
#endif
int Horn::blow(int by) { return loud + by * 5; }
int Horn::rest(int by) { return loud / (by | 1); }
EX void lamp_init(Lamp *lamp) { static const Lamp model = Lamp(); *(const void **)lamp = *(const void *const *)&model; lamp->heat = 1; }
EX void horn_init(Horn *horn) { static const Horn model = Horn(); *(const void **)horn = *(const void *const *)&model; horn->loud = 2; }

// 10. Calls through a table: the same slot, and another one.
EX int use_lamp(Lamp *lamp, int by) { return lamp->fade(by + 1) + 0x555; }
EX int use_horn(Horn *horn, int by) { return horn->rest(by + 2) + 0x666; }
EX int ask_horn(Horn *horn, int by) { return V(horn->blow(by + 3), horn->tune(by + 3)) + 0x777; }
EX int dim_lamp(Lamp *lamp, int by) { return lamp->fade(by + 4) + 0x888; }
#ifndef NEXT
EX int retired(int by) { return (by << 3) % 1021 + (by | 0x3003); }
#endif
#else
// 11. With a name in both files: used alike, of another size, and exchanged.
VAR own_speed = 41;
EX int speed_of(int by) { return own_speed * by + 0x111; }
VAR own_grown[V(2, 3)] = {42};
EX int grown_of(int by) { return own_grown[0] * by + 0x222; }
VAR own_here = 43;
VAR own_there = 44;
EX int here_of(int by) { return V(own_here, own_there) * by + 0x333; }
VAR own_idle = 45;
#endif
