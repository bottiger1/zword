// Loops over a table with an entry of 72 bytes: MSVC /O1 keeps the offset of
// the entry in a register that starts at 0, and adds the table's address at
// each access.
typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;

struct Entry {
    u32 count;
    u32 pad0[2];
    u8 flag;
    u8 other;
    u16 kind;
    u32 limit;
    u32 pad1[13];
};

Entry table[4];

// The offset steps by one entry and nothing else reads it.
extern "C" __declspec(dllexport) __declspec(noinline) int clear(int k) {
    for (int i = 0; i < 3; i++) {
        table[i].count = 0;
        table[i].flag = 0;
        table[i].other = 255;
        table[i].limit = 1000;
        table[i].kind = 0;
    }
    return k;
}

// Reads one byte of each entry.
extern "C" __declspec(dllexport) __declspec(noinline) int sum(int k) {
    for (int i = 0; i < 4; i++) {
        k += table[i].flag;
        k ^= table[i].other;
        table[i].count = k;
    }
    return k;
}

// The same through a parameter, which is a pointer.
extern "C" __declspec(dllexport) __declspec(noinline) int through(u8 *p, int k) {
    for (int i = 0; i < k; i++) {
        *p = 1;
        p[1] = 2;
        p += 3;
    }
    return k;
}
