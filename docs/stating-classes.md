# Stating a class without symbols

A stripped image without run-time type information says nothing of its classes: a virtual call reads `(**(uint64_t*)(v1->field_0 + 0x10))(v1, 1)`. State the class as two C structs, and the calls through it name their members. What you state is shown as stated: where the code contradicts it, the text says so at the call, and keeps the call as the code makes it.

1. **Find the table.** `zword vtables FILE` lists the tables whose address the code stores into objects, with the function in each slot. In the pseudocode, the class is the struct whose `field_0` such calls read.

2. **Define the object and its table.** The first member of the object points to a struct of function pointers, one for each slot, in order. Name a member for a slot you do not know, too: the offsets of those after it depend on it.

   ```sh
   zword types-define FILE --c '
   struct Shape;
   struct ShapeTable {
       int (*area)(struct Shape *s, int n);
       int (*rim)(struct Shape *s, int n);
       int (*rank)(struct Shape *s, int n);
   };
   struct Shape { struct ShapeTable *table; int k; struct Shape *next; };'
   ```

3. **State where objects are**, in this order:

   ```sh
   # A global variable that points to one: the functions that read it follow
   # (not those of a shared library that read it through its GOT).
   zword types-apply FILE --address 0x180003088 --global --type 'struct Shape *' --name first_shape
   # The parameters of a function.
   zword types-apply FILE --address 0x180001180 --signature 'int drive(struct Shape *s, int n)'
   # A variable that still has no type, by the name the pseudocode prints.
   zword types-apply FILE --address 0x180001380 --variable v1 --type 'struct Shape *' --name s
   ```

   `shown` in the last answer says whether the text now declares the variable so, and why where it does not. The call then reads `s->table->rank(s, 1)`.

4. **Name the functions in the slots**, for the listings of the table and for direct calls:

   ```sh
   zword annotate FILE --kind function_name --address 0x180001110 --value shape_rank
   ```

   Where the image does have type information, the name also stands at the virtual calls that are resolved to the slot. Only the routine that fills the slots of pure functions (`_purecall`, `__cxa_pure_virtual`) names none of them; it is known by its name, by the code of the runtime, or by tables of unrelated classes that share it.

5. **State the function of one call** that goes through a pointer nothing else explains. The address is that of the call instruction: `zword decompile FILE FUNCTION --evidence` lists it under `call_sites`.

   ```sh
   zword annotate FILE --kind call_target --address 0x1800012dc --value 0x180001370
   ```

   The text keeps the call and adds `// call target stated: ...`; `callers` and `callees` list it as stated. Where it has no effect, as at a call of an import or at an address that is no call, the answer has a `warning`.

`zword types FILE` and `zword annotations FILE` list what is stated. `decompile` with `--no-types --no-annotations` prints the text without it.
