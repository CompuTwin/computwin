ENTRY(_start)
SECTIONS {
    . = BANK_BASE;
    .text : { *(.text.start) *(.text*) }
    .rodata : { *(.rodata*) *(.srodata*) }
    .data : { *(.data*) *(.sdata*) }
    PROVIDE(__global_pointer$ = BANK_BASE + 0x800);
    .bss : { *(.bss*) *(.sbss*) *(COMMON) }
    ASSERT(. <= BANK_BASE + 0x4000, "firmware overlaps reserved workload memory")
    __stack_top = BANK_BASE + 0x8000;
    /DISCARD/ : { *(.comment) *(.eh_frame*) }
}
