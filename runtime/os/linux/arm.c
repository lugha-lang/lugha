/*
 * os/linux/arm.c — part of lugha_rt.c: what Linux on 32-bit ARM (ARMv7-A,
 * hard float) needs written for its CPU: reading the thread pointer, the
 * task switch and a new task's first entry, running on another stack, and
 * the frame a new task starts from.
 *
 * Unwinding on 32-bit ARM reads ARM's own tables (`.ARM.exidx`), not
 * DWARF's: the `.fnstart`/`.fnend` directives below write them, and
 * `.cantunwind` marks a task's first frame, where a panic's unwinding ends.
 *
 * A fragment, not compiled on its own: joined right after tasks/tasks.c
 * (`Fiber`), beside the other CPUs' files; wrapped in `#if`, so only the
 * build's own CPU's is compiled.
 */

#if defined(__arm__)

static inline uintptr_t thread_pointer(void) {
    uintptr_t tp;
    __asm__ volatile("mrc p15, 0, %0, c13, c0, 3" : "=r"(tp));
    return tp;
}

/* x86_64.c's switch for 32-bit ARM: AAPCS's callee-saved registers, r4–r11,
 * the link register and d8–d15, and FPSCR, the rounding mode, in a 112-byte
 * frame: r3 is saved only to keep `sp` 8-byte aligned, as AAPCS requires.
 * From `sp` up: r3–r11 and lr (words 0–9), d8–d15 (bytes 40–103), FPSCR
 * (byte 104) and 4 bytes of padding. Written in ARM state; `bx` returns to
 * either state. */
__asm__(".text\n"
        ".arm\n"
        ".globl lugha_rt_task_swap\n"
        ".type lugha_rt_task_swap, %function\n"
        ".p2align 2\n"
        "lugha_rt_task_swap:\n"
        "    sub sp, sp, #8\n"
        "    vmrs r12, fpscr\n"
        "    str r12, [sp]\n"
        "    vpush {d8-d15}\n"
        "    push {r3-r11, lr}\n"
        "    str sp, [r0]\n"
        "    mov sp, r1\n"
        "    pop {r3-r11, lr}\n"
        "    vpop {d8-d15}\n"
        "    ldr r12, [sp]\n"
        "    vmsr fpscr, r12\n"
        "    add sp, sp, #8\n"
        "    bx lr\n"
        ".size lugha_rt_task_swap, .-lugha_rt_task_swap\n"
        /* A new fiber's first return lands here, its fiber in r4. */
        ".globl lugha_rt_task_boot\n"
        ".type lugha_rt_task_boot, %function\n"
        ".p2align 2\n"
        "lugha_rt_task_boot:\n"
        /* The fiber's outermost frame: unwinding stops here. */
        "    .fnstart\n"
        "    .cantunwind\n"
        "    mov r0, r4\n"
        "    bl lugha_rt_task_fiber_main\n"
        "    udf #0\n"
        "    .fnend\n"
        ".size lugha_rt_task_boot, .-lugha_rt_task_boot\n");

/* `lugha_rt_on_stack` (tasks/stacks.c): calls `fn(arg)` (r0, r1) on the
 * stack whose top is r2, then comes back; r4 keeps the old stack pointer,
 * which is how an unwind finds its way back across. */
__asm__(".text\n"
        ".arm\n"
        ".globl lugha_rt_on_stack\n"
        ".type lugha_rt_on_stack, %function\n"
        ".p2align 2\n"
        "lugha_rt_on_stack:\n"
        "    .fnstart\n"
        "    push {r4, lr}\n"
        "    .save {r4, lr}\n"
        "    mov r4, sp\n"
        "    .setfp r4, sp\n"
        "    mov sp, r2\n"
        "    mov r12, r0\n"
        "    mov r0, r1\n"
        "    blx r12\n"
        "    mov sp, r4\n"
        "    pop {r4, pc}\n"
        "    .fnend\n"
        ".size lugha_rt_on_stack, .-lugha_rt_on_stack\n");

/* The frame a new fiber's first switch pops (tasks/spawn.c's `fiber_frame`),
 * landing in `lugha_rt_task_boot`; where its stack pointer starts. */
static void *cpu_first_frame(Fiber *f) {
    /* The switch's 112-byte frame, all zero (FPSCR 0 is round-to-nearest,
     * no traps) but r4 (word 1) = the fiber and lr (word 9) = boot, the
     * address its `bx` takes; `sp` ends at `top`, 8-byte aligned. */
    uint32_t *frame = (uint32_t *)(f->top - 112);
    memset(frame, 0, 112);
    frame[1] = (uint32_t)(uintptr_t)f;
    frame[9] = (uint32_t)(uintptr_t)lugha_rt_task_boot;
    return frame;
}

#endif
