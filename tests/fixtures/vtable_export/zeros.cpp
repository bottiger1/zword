// Tables of classes with a virtual base: the offsets before the header are
// zero here, as are the header's words without type information.
struct Root {
    virtual int first();
};
int Root::first() { return 1; }

struct Used : virtual Root {
    int first() override;
    int used;
};
int Used::first() { return used; }

// No code makes one.
struct Kept : virtual Root {
    int first() override;
    int kept;
};
int Kept::first() { return kept + 1; }

// Abstract, with a destructor nothing needs: its two entries are zeros. No
// code makes one, so nothing says where its table starts.
struct Bare {
    virtual ~Bare() {}
    virtual int open() = 0;
    virtual int given();
};
int Bare::given() { return 2; }

__attribute__((visibility("default"))) Root *make_used() { return new Used; }
