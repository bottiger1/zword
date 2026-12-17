/* kvset.ld: gather .kv.set into an output section of its own, between
   bounds of the script's own. */
SECTIONS
{
  .kv.set : ALIGN(8) { __kv_begin = .; KEEP(*(.kv.set)) __kv_end = .; }
}
INSERT AFTER .rodata;
