// Reading a status register is an effect of its own: the value of each read
// below is used for nothing, and is left in the register whose low byte or
// word then holds what the function returns.
typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;

#ifdef _MSC_VER
#define EX extern "C" __declspec(dllexport)
#else
#define EX extern "C" __attribute__((visibility("default")))
#endif

struct Port {
    volatile u32 state;
    volatile u32 data;
};

static volatile u32 armed;
static volatile u32 armed_twice[2];

EX void arm(u32 value) {
    armed = value;
    armed_twice[value & 1] = value;
}

EX u8 less(volatile int *status, int a, int b) {
    (void)*status;
    return a < b;
}

EX signed char one(volatile u32 *status) {
    (void)*status;
    return 1;
}

EX bool yes(volatile u32 *status) {
    (void)*status;
    return true;
}

EX u16 word(volatile u32 *status) {
    (void)*status;
    return 0x1234;
}

EX u8 through(volatile u32 **status) {
    (void)**status;
    return 7;
}

EX u8 member(Port *port) {
    (void)port->data;
    return 3;
}

EX u8 element(volatile u32 *status, int i) {
    (void)status[i];
    return 5;
}

EX u8 global(void) {
    (void)armed;
    return 6;
}

EX bool global_yes(void) {
    (void)armed;
    return true;
}

EX u8 global_element(void) {
    (void)armed_twice[1];
    return 8;
}

EX void leave(volatile u32 *status, int skip) {
    if (skip) {
        armed = 2;
        return;
    }
    (void)status[3];
}

// Only the low byte of the register is written.
EX void leave_byte(volatile u8 *status, int skip) {
    if (skip) {
        armed = skip;
        return;
    }
    armed = 2;
    (void)*status;
}
