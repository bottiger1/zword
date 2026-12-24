// Classes of a library built without debug information.
struct Left { int a0, a1; virtual int left(int by); };
struct Right { int p0, p1; virtual int right(int by); virtual void set(int to); };
// `right` and `set` are called with the address of the `Right` in a `Both`.
struct Both : Left, Right {
    int d0, d1;
    int right(int by) override;
    void set(int to) override;
    int plain(int by);
};
// No base but `Both`: the same.
struct Below : Both { int e0; void set(int to) override; };
struct Shared : virtual Right { int s0; void set(int to) override; };
// One table: called with the address of the object.
struct Only : Left { int o0; int left(int by) override; };
