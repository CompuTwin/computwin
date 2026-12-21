.section .text.start
.global _start
_start:
    .option push
    .option norelax
    la gp, __global_pointer$
    .option pop
    la sp, __stack_top
    call main
    lui t0, 0x80000
    or a0, a0, t0
    lui t1, 0x10000
    sw a0, 0x40(t1)
1:  j 1b
