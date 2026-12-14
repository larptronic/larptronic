// setjmp/longjmp for wasm32 without the exception-handling proposal: implemented with
// Binaryen Asyncify (lt_sjlj.c). Only valid for MicroPython's LIFO nlr_buf usage.
#ifndef LT_SETJMP_H
#define LT_SETJMP_H
typedef struct {
    void *cur, *end;          // Asyncify data header (must come first)
    void *snap_start, *snap_end; // this buffer's saved call stack
    void *sp;                 // __stack_pointer at setjmp time
    int value, state;
} jmp_buf[1];
// The caller's stack pointer is taken in the caller: lt_setjmp may get its own frame.
void *lt_get_sp(void);
int lt_setjmp(jmp_buf env, void *caller_sp) __attribute__((returns_twice));
void lt_longjmp(jmp_buf env, int value); // returns only into Asyncify unwinding
#define setjmp(env) lt_setjmp(env, lt_get_sp())
#define longjmp(env, v) lt_longjmp(env, v)
#endif
