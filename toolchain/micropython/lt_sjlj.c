// setjmp/longjmp on Asyncify, after the technique of Ruby's wasm port (wasm/setjmp.c):
// - setjmp unwinds the whole wasm call stack into the jmp_buf's snapshot, then lt_run rewinds
//   it at once, so setjmp returns 0 with every frame intact;
// - longjmp unwinds into a scratch buffer (discarding the frames below the target) and lt_run
//   rewinds the target's snapshot, so the setjmp call returns again with `value`.
// Snapshots live in a LIFO arena that follows MicroPython's nlr_buf chain.
#include <setjmp.h>
#include <stdint.h>
#include "py/mpstate.h"

#define ASYNCIFY(name) __attribute__((import_module("asyncify"), import_name(#name)))
ASYNCIFY(start_unwind) void asyncify_start_unwind(void *buf);
ASYNCIFY(stop_unwind) void asyncify_stop_unwind(void);
ASYNCIFY(start_rewind) void asyncify_start_rewind(void *buf);
ASYNCIFY(stop_rewind) void asyncify_stop_rewind(void);
void lt_set_sp(void *sp);
void lt_fatal(const char *msg);

enum { CAPTURING = 1, CAPTURED, RETURNING };

#define ARENA_SIZE (192 * 1024)
uint8_t lt_sjlj_arena[ARENA_SIZE];
static uint8_t scratch[64 * 1024];
static struct { void *cur, *end; } scratch_hdr;
static jmp_buf *active;    // the jmp_buf whose unwind is in flight
static jmp_buf *rewinding; // the jmp_buf being rewound into

void *lt_sjlj_arena_top(void) {
    nlr_buf_t *top = MP_STATE_THREAD(nlr_top);
    return top ? top->jmpbuf->snap_end : lt_sjlj_arena;
}

int lt_setjmp(jmp_buf env, void *caller_sp) {
    if (rewinding == (jmp_buf *)env) { // re-entered by lt_run's rewind
        asyncify_stop_rewind();
        rewinding = 0;
        int v = env->state == RETURNING ? env->value : 0;
        env->state = CAPTURED;
        return v;
    }
    // First call. MicroPython pushed this buffer just before: its snapshot goes after its parent's.
    nlr_buf_t *top = MP_STATE_THREAD(nlr_top);
    if (!top || top->jmpbuf != env) {
        lt_fatal("setjmp outside nlr_push");
    }
    env->snap_start = top->prev ? top->prev->jmpbuf->snap_end : (void *)lt_sjlj_arena;
    env->cur = env->snap_start;
    env->end = lt_sjlj_arena + ARENA_SIZE;
    env->sp = caller_sp;
    env->state = CAPTURING;
    active = (jmp_buf *)env;
    asyncify_start_unwind(env);
    return -1; // not observed: execution continues in lt_run
}

void lt_longjmp(jmp_buf env, int value) {
    env->state = RETURNING;
    env->value = value ? value : 1;
    active = (jmp_buf *)env;
    scratch_hdr.cur = scratch;
    scratch_hdr.end = scratch + sizeof scratch;
    asyncify_start_unwind(&scratch_hdr);
    // Returning lets Asyncify unwind every caller; lt_run then rewinds the target.
}

// Runs `fn` with setjmp/longjmp support. Must not be instrumented by Asyncify itself beyond
// the stop_unwind directly after the call (same trick as Ruby's rb_wasm_rt_start).
void lt_run(void (*fn)(void)) {
    for (;;) {
        fn();
        asyncify_stop_unwind();
        jmp_buf *env = active;
        if (!env) {
            return; // fn returned normally
        }
        active = 0;
        if ((*env)->state == CAPTURING) {
            (*env)->snap_end = (*env)->cur;
        } else {
            lt_set_sp((*env)->sp); // frames below the target are gone
        }
        (*env)->cur = (*env)->snap_end;
        rewinding = env;
        asyncify_start_rewind(*env);
    }
}
