# class_fields

`fields.so` (x86-64 ELF) and `fields.dll` (x86-64 PE) are built by
`build.sh` from `fields.cpp` with zig 0.17.1 (`zig c++ -O2`, hidden
visibility, no runtime libraries, stripped). Both keep their Itanium RTTI;
the three C++ runtime vtables it points to are undefined on ELF and imported
on PE. The build is reproducible. `fields-tables.so` is the same code with
only its `_ZTV` vtable symbols (SHA-256
`87944596c499d91977037164892cf6bee0fdeb0d16c4f4e7e4186a3a51bf9faa`): their
sizes give the tables' extent, which a stripped image does not.

Each method touches a few fields of its class, so a class's structure is
known only from all of its methods together.

| Function | ELF | PE | Fields through `this` |
|---|---|---|---|
| `Circle::area` | 0x2040 | 0x180001330 | `radius` (float, 0x10), `size` (0x8) |
| `Circle::grow` | 0x2060 | 0x180001350 | `radius`, `size` (float result on ELF) |
| `Circle::count` | 0x2080 | 0x180001370 | `size`, `flags` (byte, 0xc) |
| `Shape::grow` (held by Box) | 0x2090 | 0x180001380 | `size` |
| `Box::area` | 0x20b0 | 0x1800013a0 | `width` (0x28), `height` (0x2c) |
| `Box::count` | 0x20c0 | 0x1800013b0 | `size`, `wide` (0x30) |
| `Box::label` | 0x20d0 | 0x1800013c0 | `Labelled::id` (0x18), `width` |
| `Box::sum` | 0x20e0 | 0x1800013d0 | `head` (pointer, 0x38) |
| `Box::label` (second base) | 0x2100 | 0x1800013f0 | `this` is Box + 0x10 |
| `Crate::area` | 0x2140 | 0x180001430 | `width`, `height`, `depth` (0x40) |
| `Crate::grow` | 0x2160 | 0x180001450 | `height`, `depth` |
| `Item::weigh` | 0x2170 | 0x180001460 | `grams` (0x8); `Tagged` is a virtual base |
| `Tagged::tag` (in Item) | 0x2180 | 0x180001470 | `this` is Item + 0x10 |

Box derives from Shape (at 0) and Labelled (at 0x10); Crate derives from
Box.
