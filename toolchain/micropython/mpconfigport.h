// MicroPython configuration for the fast-mode ESP32 board (wasm32, Asyncify NLR; see lt_sjlj.c).
#include <port/mpconfigport_common.h>

#define MICROPY_CONFIG_ROM_LEVEL                (MICROPY_CONFIG_ROM_LEVEL_CORE_FEATURES)
#define MICROPY_ENABLE_COMPILER                 (1)
#define MICROPY_ENABLE_GC                       (1)
#define MICROPY_NLR_SETJMP                      (1)
#define MICROPY_FLOAT_IMPL                      (MICROPY_FLOAT_IMPL_FLOAT)
#define MICROPY_LONGINT_IMPL                    (MICROPY_LONGINT_IMPL_MPZ)
#define MICROPY_ERROR_REPORTING                 (MICROPY_ERROR_REPORTING_NORMAL)
#define MICROPY_ENABLE_SOURCE_LINE              (1)
#define MICROPY_PY_GC                           (1)
#define MICROPY_PY_SYS                          (0)
#define MICROPY_PY_TIME                         (0) // provided by lt_port.c
#define MICROPY_PY_MACHINE                      (0) // provided by lt_port.c
#define MICROPY_ENABLE_EXTERNAL_IMPORT          (0)
#define MICROPY_HELPER_REPL                     (0)
#define MICROPY_ENABLE_SCHEDULER                (1) // Pin.irq / Timer callbacks are soft IRQs
#define MICROPY_PY_BUILTINS_FLOAT               (1)
#define MICROPY_PY_MATH                         (1)
#define MICROPY_PY_IO                           (0) // no filesystem
#define MICROPY_STACK_CHECK                     (1)
// Handlers (lt_isr) can run while the main call is paused anywhere: mask them around the scheduler queue.
unsigned int lt_irq_off(void);
void lt_irq_restore(unsigned int was_on);
#define MICROPY_BEGIN_ATOMIC_SECTION()          lt_irq_off()
#define MICROPY_END_ATOMIC_SECTION(state)       lt_irq_restore(state)
