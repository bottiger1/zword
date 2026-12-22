enum Mode { MODE_IDLE = 0, MODE_RUN = 3, MODE_GO = 3, MODE_END = 7 };
enum Caps { CAP_SWIM = 1, CAP_FLY = 2, CAP_DIG = 8 };
struct Point { float x; float y; float z; };
union Slot { float f; int i; unsigned char b[4]; };
struct Item {
    struct Item *next;
    struct Item **table;
    struct Point at;
    enum Mode mode;
    enum Caps caps;
    union Slot slot;
    long long wide_mode;
    unsigned low : 3;
    unsigned kind : 5;
    unsigned rest : 24;
    float weight;
};
