// MicroPython fast-mode runtime: the interpreter runs the script in `lt_script` from setup();
// pins, time and print go through the same `hal` imports as C++ sketches (toolchain/include).
#include <string.h>
#include "py/compile.h"
#include "py/gc.h"
#include "py/mperrno.h"
#include "py/mphal.h"
#include "py/runtime.h"
#include "py/stackctrl.h"

#define HAL(name) __attribute__((import_module("hal"), import_name(#name)))
HAL(pin_mode) void hal_pin_mode(int32_t pin, int32_t mode);
HAL(digital_write) void hal_digital_write(int32_t pin, int32_t value);
HAL(digital_read) int32_t hal_digital_read(int32_t pin);
HAL(analog_read) int32_t hal_analog_read(int32_t pin);
HAL(delay_us) void hal_delay_us(int64_t us);
HAL(micros) int64_t hal_micros(void);
HAL(serial_write) void hal_serial_write(const void *ptr, int32_t len);
HAL(uart_begin) void hal_uart_begin(int32_t port, int32_t baud);
HAL(uart_write) void hal_uart_write(int32_t port, const void *ptr, int32_t len);
HAL(uart_available) int32_t hal_uart_available(int32_t port);
HAL(uart_read) int32_t hal_uart_read(int32_t port);
HAL(i2c_start) int32_t hal_i2c_start(int32_t sda, int32_t scl, int32_t addr, int32_t read);
HAL(i2c_write) int32_t hal_i2c_write(int32_t byte);
HAL(i2c_read) int32_t hal_i2c_read(int32_t ack);
HAL(i2c_stop) void hal_i2c_stop(void);
HAL(spi_transfer) int32_t hal_spi_transfer(int32_t sck, int32_t mosi, int32_t miso, int32_t byte);
HAL(attach_interrupt) void hal_attach_interrupt(int32_t pin, int32_t mode, int32_t slot);
HAL(irq_enable) void hal_irq_enable(int32_t on);
HAL(irq_wake) void hal_irq_wake(void);
HAL(timer_set) void hal_timer_set(int32_t id, int64_t period_us, int32_t periodic, int32_t slot);
HAL(pwm_write) void hal_pwm_write(int32_t pin, int32_t period_ns, int32_t high_ns);
HAL(radio_mac) void hal_radio_mac(void *out);
HAL(radio_active) void hal_radio_active(int32_t on);
HAL(radio_send) int32_t hal_radio_send(const void *peer, const void *data, int32_t len);
HAL(radio_available) int32_t hal_radio_available(void);
HAL(radio_recv) int32_t hal_radio_recv(void *out, int32_t cap);
HAL(sleep) void hal_sleep(int32_t on);
HAL(deep_sleep) void hal_deep_sleep(int64_t us);
HAL(wait_irq) void hal_wait_irq(int64_t us);
HAL(wifi_connect) void hal_wifi_connect(int32_t on);
HAL(wifi_status) int32_t hal_wifi_status(void);
HAL(wifi_ip) int32_t hal_wifi_ip(void);
HAL(udp_bind) void hal_udp_bind(int32_t port, int32_t on);
HAL(udp_send) int32_t hal_udp_send(int32_t ip, int32_t port, int32_t from, const void *ptr, int32_t len);
HAL(udp_available) int32_t hal_udp_available(int32_t port);
HAL(udp_recv) int32_t hal_udp_recv(int32_t port, void *ptr, int32_t cap);

void lt_run(void (*fn)(void));
void *lt_get_sp(void);
void *lt_sjlj_arena_top(void);
extern uint8_t lt_sjlj_arena[];

// The host writes main.py here (NUL-terminated) before calling setup().
char lt_script[32 * 1024];
const int32_t lt_script_cap = sizeof lt_script;
static char heap[96 * 1024];
static void *stack_top;

void lt_fatal(const char *msg) {
    hal_serial_write(msg, strlen(msg));
    __builtin_trap();
}

void mp_hal_stdout_tx_strn_cooked(const char *str, size_t len) {
    hal_serial_write(str, len);
}

// Roots: the shadow stack (pointer locals are spilled there by Binaryen --spill-pointers)
// and the setjmp snapshots, which hold copies of wasm locals.
void gc_collect(void) {
    gc_collect_start();
    void **sp = lt_get_sp();
    gc_collect_root(sp, ((uintptr_t)stack_top - (uintptr_t)sp) / sizeof(void *));
    gc_collect_root((void **)lt_sjlj_arena, ((uintptr_t)lt_sjlj_arena_top() - (uintptr_t)lt_sjlj_arena) / sizeof(void *));
    gc_collect_end();
}

void nlr_jump_fail(void *val) {
    lt_fatal("FATAL: uncaught NLR\n");
    for (;;) {
    }
}

void __assert_func(const char *file, int line, const char *func, const char *expr) {
    lt_fatal("FATAL: assertion failed\n");
}

static void run_script(void) {
    nlr_buf_t nlr;
    if (nlr_push(&nlr) == 0) {
        mp_lexer_t *lex = mp_lexer_new_from_str_len(qstr_from_str("main.py"), lt_script, strlen(lt_script), 0);
        qstr source_name = lex->source_name;
        mp_parse_tree_t tree = mp_parse(lex, MP_PARSE_FILE_INPUT);
        mp_call_function_0(mp_compile(&tree, source_name, false));
        nlr_pop();
    } else {
        mp_obj_print_exception(&mp_plat_print, (mp_obj_t)nlr.ret_val);
    }
}

__attribute__((export_name("setup"))) void setup(void) {
    stack_top = lt_get_sp();
    mp_stack_set_top(stack_top);
    // The shadow stack sits below stack_top (wasm-ld --stack-first); keep headroom for C frames.
    mp_stack_set_limit((uintptr_t)stack_top - 8 * 1024);
    gc_init(heap, heap + sizeof heap);
    mp_init();
    lt_run(run_script);
}

__attribute__((export_name("loop"))) void loop(void) {
    hal_delay_us(1000); // script finished: idle
}

// ---- time ----

#define TICKS_PERIOD (1 << 29)
static mp_obj_t ticks(int64_t v) {
    return MP_OBJ_NEW_SMALL_INT(v & (TICKS_PERIOD - 1));
}
// A handler that fires during the delay wakes it (lt_isr), runs here, then the sleep goes on.
static mp_obj_t sleep_us(int64_t us) {
    int64_t end = hal_micros() + us;
    for (int64_t left = us; left > 0; left = end - hal_micros()) {
        hal_delay_us(left);
        mp_handle_pending(MP_HANDLE_PENDING_CALLBACKS_AND_EXCEPTIONS);
    }
    return mp_const_none;
}
static mp_obj_t time_sleep(mp_obj_t s) {
    return sleep_us((int64_t)(mp_obj_get_float(s) * 1e6f));
}
static mp_obj_t time_sleep_ms(mp_obj_t ms) {
    return sleep_us((int64_t)mp_obj_get_int(ms) * 1000);
}
static mp_obj_t time_sleep_us(mp_obj_t us) {
    return sleep_us(mp_obj_get_int(us));
}
static mp_obj_t time_ticks_ms(void) {
    return ticks(hal_micros() / 1000);
}
static mp_obj_t time_ticks_us(void) {
    return ticks(hal_micros());
}
static mp_obj_t time_ticks_diff(mp_obj_t end, mp_obj_t start) {
    mp_int_t d = (MP_OBJ_SMALL_INT_VALUE(end) - MP_OBJ_SMALL_INT_VALUE(start) + TICKS_PERIOD / 2) & (TICKS_PERIOD - 1);
    return MP_OBJ_NEW_SMALL_INT(d - TICKS_PERIOD / 2);
}
static MP_DEFINE_CONST_FUN_OBJ_1(time_sleep_obj, time_sleep);
static MP_DEFINE_CONST_FUN_OBJ_1(time_sleep_ms_obj, time_sleep_ms);
static MP_DEFINE_CONST_FUN_OBJ_1(time_sleep_us_obj, time_sleep_us);
static MP_DEFINE_CONST_FUN_OBJ_0(time_ticks_ms_obj, time_ticks_ms);
static MP_DEFINE_CONST_FUN_OBJ_0(time_ticks_us_obj, time_ticks_us);
static MP_DEFINE_CONST_FUN_OBJ_2(time_ticks_diff_obj, time_ticks_diff);
static const mp_rom_map_elem_t time_globals_table[] = {
    { MP_ROM_QSTR(MP_QSTR___name__), MP_ROM_QSTR(MP_QSTR_time) },
    { MP_ROM_QSTR(MP_QSTR_sleep), MP_ROM_PTR(&time_sleep_obj) },
    { MP_ROM_QSTR(MP_QSTR_sleep_ms), MP_ROM_PTR(&time_sleep_ms_obj) },
    { MP_ROM_QSTR(MP_QSTR_sleep_us), MP_ROM_PTR(&time_sleep_us_obj) },
    { MP_ROM_QSTR(MP_QSTR_ticks_ms), MP_ROM_PTR(&time_ticks_ms_obj) },
    { MP_ROM_QSTR(MP_QSTR_ticks_us), MP_ROM_PTR(&time_ticks_us_obj) },
    { MP_ROM_QSTR(MP_QSTR_ticks_diff), MP_ROM_PTR(&time_ticks_diff_obj) },
};
static MP_DEFINE_CONST_DICT(time_globals, time_globals_table);
const mp_obj_module_t lt_time_module = { .base = { &mp_type_module }, .globals = (mp_obj_dict_t *)&time_globals };
MP_REGISTER_MODULE(MP_QSTR_time, lt_time_module);

// ---- soft IRQs: Pin.irq and machine.Timer callbacks ----

// Slot k holds (callback, arg) at handlers[2k]; pins use slots 0..39, timers 40..43.
#define IRQ_PIN_SLOTS 40
#define IRQ_TIMERS 4
MP_REGISTER_ROOT_POINTER(mp_obj_t lt_irq_handlers[2 * (IRQ_PIN_SLOTS + IRQ_TIMERS)]);

static bool irq_on = true;
unsigned int lt_irq_off(void) {
    bool was = irq_on;
    irq_on = false;
    hal_irq_enable(0);
    return was;
}
void lt_irq_restore(unsigned int was_on) {
    irq_on = was_on;
    hal_irq_enable(was_on);
}

// The board calls this on an edge or timer deadline; the callback runs later in the main call.
__attribute__((export_name("lt_isr"))) void lt_isr(int32_t slot) {
    mp_obj_t *h = &MP_STATE_VM(lt_irq_handlers)[2 * slot];
    if (h[0] != MP_OBJ_NULL && mp_sched_schedule(h[0], h[1])) {
        hal_irq_wake();
    }
}

static void irq_set(int slot, mp_obj_t callback, mp_obj_t arg) {
    mp_obj_t *h = &MP_STATE_VM(lt_irq_handlers)[2 * slot];
    h[0] = callback == mp_const_none ? MP_OBJ_NULL : callback;
    h[1] = arg;
}

// ---- machine.Pin, machine.ADC ----

enum { PIN_IN = 0, PIN_OUT = 1, PIN_PULL_UP = 2 }; // hal pin_mode codes (INPUT, OUTPUT, INPUT_PULLUP)

typedef struct {
    mp_obj_base_t base;
    mp_int_t id;
} pin_obj_t;

static const mp_obj_type_t pin_type;
static const mp_obj_type_t adc_type;

static mp_obj_t pin_make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    enum { ARG_id, ARG_mode, ARG_pull, ARG_value };
    static const mp_arg_t allowed[] = {
        { MP_QSTR_id, MP_ARG_REQUIRED | MP_ARG_INT },
        { MP_QSTR_mode, MP_ARG_INT, { .u_int = -1 } },
        { MP_QSTR_pull, MP_ARG_OBJ, { .u_rom_obj = MP_ROM_NONE } },
        { MP_QSTR_value, MP_ARG_KW_ONLY | MP_ARG_OBJ, { .u_rom_obj = MP_ROM_NONE } },
    };
    mp_arg_val_t a[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all_kw_array(n_args, n_kw, args, MP_ARRAY_SIZE(allowed), allowed, a);
    pin_obj_t *self = mp_obj_malloc(pin_obj_t, type);
    self->id = a[ARG_id].u_int;
    if (a[ARG_value].u_obj != mp_const_none) {
        hal_digital_write(self->id, mp_obj_is_true(a[ARG_value].u_obj));
    }
    if (a[ARG_mode].u_int == PIN_OUT) {
        hal_pin_mode(self->id, PIN_OUT);
    } else if (a[ARG_mode].u_int == PIN_IN) {
        hal_pin_mode(self->id, a[ARG_pull].u_obj == MP_OBJ_NEW_SMALL_INT(PIN_PULL_UP) ? PIN_PULL_UP : PIN_IN);
    }
    return MP_OBJ_FROM_PTR(self);
}

static mp_obj_t pin_value(size_t n_args, const mp_obj_t *args) {
    pin_obj_t *self = MP_OBJ_TO_PTR(args[0]);
    if (n_args == 1) {
        return MP_OBJ_NEW_SMALL_INT(hal_digital_read(self->id) != 0);
    }
    hal_digital_write(self->id, mp_obj_is_true(args[1]));
    return mp_const_none;
}
static mp_obj_t pin_on(mp_obj_t self) {
    hal_digital_write(((pin_obj_t *)MP_OBJ_TO_PTR(self))->id, 1);
    return mp_const_none;
}
static mp_obj_t pin_off(mp_obj_t self) {
    hal_digital_write(((pin_obj_t *)MP_OBJ_TO_PTR(self))->id, 0);
    return mp_const_none;
}
// irq(handler=None, trigger=IRQ_FALLING | IRQ_RISING): ESP32 trigger bits to hal modes (CHANGE 1, FALLING 2, RISING 3).
static mp_obj_t pin_irq(size_t n_args, const mp_obj_t *pos, mp_map_t *kw) {
    enum { ARG_handler, ARG_trigger, ARG_hard };
    static const mp_arg_t allowed[] = {
        { MP_QSTR_handler, MP_ARG_OBJ, { .u_rom_obj = MP_ROM_NONE } },
        { MP_QSTR_trigger, MP_ARG_INT, { .u_int = 3 } },
        { MP_QSTR_hard, MP_ARG_BOOL, { .u_bool = false } }, // ignored: always soft
    };
    mp_arg_val_t a[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all(n_args - 1, pos + 1, kw, MP_ARRAY_SIZE(allowed), allowed, a);
    mp_int_t id = ((pin_obj_t *)MP_OBJ_TO_PTR(pos[0]))->id;
    mp_int_t trigger = a[ARG_trigger].u_int & 3;
    if (id < 0 || id >= IRQ_PIN_SLOTS) {
        mp_raise_ValueError(MP_ERROR_TEXT("invalid pin"));
    }
    bool off = a[ARG_handler].u_obj == mp_const_none || trigger == 0;
    irq_set(id, off ? mp_const_none : a[ARG_handler].u_obj, pos[0]);
    hal_attach_interrupt(id, off ? 0xff : trigger == 3 ? 1 : trigger == 2 ? 2 : 3, id);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_KW(pin_irq_obj, 1, pin_irq);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(pin_value_obj, 1, 2, pin_value);
static MP_DEFINE_CONST_FUN_OBJ_1(pin_on_obj, pin_on);
static MP_DEFINE_CONST_FUN_OBJ_1(pin_off_obj, pin_off);
static const mp_rom_map_elem_t pin_locals_table[] = {
    { MP_ROM_QSTR(MP_QSTR_value), MP_ROM_PTR(&pin_value_obj) },
    { MP_ROM_QSTR(MP_QSTR_on), MP_ROM_PTR(&pin_on_obj) },
    { MP_ROM_QSTR(MP_QSTR_off), MP_ROM_PTR(&pin_off_obj) },
    { MP_ROM_QSTR(MP_QSTR_IN), MP_ROM_INT(PIN_IN) },
    { MP_ROM_QSTR(MP_QSTR_OUT), MP_ROM_INT(PIN_OUT) },
    { MP_ROM_QSTR(MP_QSTR_PULL_UP), MP_ROM_INT(PIN_PULL_UP) },
    { MP_ROM_QSTR(MP_QSTR_irq), MP_ROM_PTR(&pin_irq_obj) },
    { MP_ROM_QSTR(MP_QSTR_IRQ_RISING), MP_ROM_INT(1) },
    { MP_ROM_QSTR(MP_QSTR_IRQ_FALLING), MP_ROM_INT(2) },
};
static MP_DEFINE_CONST_DICT(pin_locals, pin_locals_table);
static MP_DEFINE_CONST_OBJ_TYPE(pin_type, MP_QSTR_Pin, MP_TYPE_FLAG_NONE, make_new, pin_make_new, locals_dict, &pin_locals);

static mp_obj_t adc_make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    mp_arg_check_num(n_args, n_kw, 1, 1, false);
    pin_obj_t *self = mp_obj_malloc(pin_obj_t, type);
    self->id = mp_obj_is_type(args[0], &pin_type) ? ((pin_obj_t *)MP_OBJ_TO_PTR(args[0]))->id : mp_obj_get_int(args[0]);
    return MP_OBJ_FROM_PTR(self);
}
// The host answers with the ESP32's 12-bit code (app-core BoardModel::adc_max).
static mp_obj_t adc_read_u16(mp_obj_t self) {
    int32_t raw = hal_analog_read(((pin_obj_t *)MP_OBJ_TO_PTR(self))->id);
    return MP_OBJ_NEW_SMALL_INT(raw * 65535 / 4095);
}
static MP_DEFINE_CONST_FUN_OBJ_1(adc_read_u16_obj, adc_read_u16);
static const mp_rom_map_elem_t adc_locals_table[] = {
    { MP_ROM_QSTR(MP_QSTR_read_u16), MP_ROM_PTR(&adc_read_u16_obj) },
};
static MP_DEFINE_CONST_DICT(adc_locals, adc_locals_table);
static MP_DEFINE_CONST_OBJ_TYPE(adc_type, MP_QSTR_ADC, MP_TYPE_FLAG_NONE, make_new, adc_make_new, locals_dict, &adc_locals);

// ---- machine.UART: non-blocking (timeout=0) reads, like MicroPython with no data waiting ----
// shortcut: fixed pins per port (board data: UART0 TX0/RX0, UART2 TX2/RX2); tx=/rx= remapping is ignored.

static const mp_obj_type_t uart_type;

static mp_obj_t uart_make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    enum { ARG_id, ARG_baudrate, ARG_tx, ARG_rx };
    static const mp_arg_t allowed[] = {
        { MP_QSTR_id, MP_ARG_REQUIRED | MP_ARG_INT },
        { MP_QSTR_baudrate, MP_ARG_INT, { .u_int = 115200 } },
        { MP_QSTR_tx, MP_ARG_KW_ONLY | MP_ARG_OBJ, { .u_rom_obj = MP_ROM_NONE } },
        { MP_QSTR_rx, MP_ARG_KW_ONLY | MP_ARG_OBJ, { .u_rom_obj = MP_ROM_NONE } },
    };
    mp_arg_val_t a[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all_kw_array(n_args, n_kw, args, MP_ARRAY_SIZE(allowed), allowed, a);
    pin_obj_t *self = mp_obj_malloc(pin_obj_t, type);
    self->id = a[ARG_id].u_int;
    hal_uart_begin(self->id, a[ARG_baudrate].u_int);
    return MP_OBJ_FROM_PTR(self);
}

static mp_int_t uart_id(mp_obj_t self) {
    return ((pin_obj_t *)MP_OBJ_TO_PTR(self))->id;
}

static mp_obj_t uart_any(mp_obj_t self) {
    return MP_OBJ_NEW_SMALL_INT(hal_uart_available(uart_id(self)));
}

static mp_obj_t uart_write(mp_obj_t self, mp_obj_t buf) {
    mp_buffer_info_t b;
    mp_get_buffer_raise(buf, &b, MP_BUFFER_READ);
    hal_uart_write(uart_id(self), b.buf, b.len);
    return MP_OBJ_NEW_SMALL_INT(b.len);
}

// Reads up to `max` waiting bytes, stopping after `stop` (-1: none); None when nothing waits.
static mp_obj_t uart_take(mp_obj_t self, mp_int_t max, int stop) {
    vstr_t v;
    vstr_init(&v, 16);
    while ((max < 0 || (mp_int_t)v.len < max) && hal_uart_available(uart_id(self)) > 0) {
        int c = hal_uart_read(uart_id(self));
        vstr_add_byte(&v, c);
        if (c == stop) {
            break;
        }
    }
    if (v.len == 0) {
        vstr_clear(&v);
        return mp_const_none;
    }
    return mp_obj_new_bytes_from_vstr(&v);
}

static mp_obj_t uart_read(size_t n_args, const mp_obj_t *args) {
    return uart_take(args[0], n_args > 1 ? mp_obj_get_int(args[1]) : -1, -1);
}

static mp_obj_t uart_readline(mp_obj_t self) {
    return uart_take(self, -1, '\n');
}

static MP_DEFINE_CONST_FUN_OBJ_1(uart_any_obj, uart_any);
static MP_DEFINE_CONST_FUN_OBJ_2(uart_write_obj, uart_write);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(uart_read_obj, 1, 2, uart_read);
static MP_DEFINE_CONST_FUN_OBJ_1(uart_readline_obj, uart_readline);
static const mp_rom_map_elem_t uart_locals_table[] = {
    { MP_ROM_QSTR(MP_QSTR_any), MP_ROM_PTR(&uart_any_obj) },
    { MP_ROM_QSTR(MP_QSTR_write), MP_ROM_PTR(&uart_write_obj) },
    { MP_ROM_QSTR(MP_QSTR_read), MP_ROM_PTR(&uart_read_obj) },
    { MP_ROM_QSTR(MP_QSTR_readline), MP_ROM_PTR(&uart_readline_obj) },
};
static MP_DEFINE_CONST_DICT(uart_locals, uart_locals_table);
static MP_DEFINE_CONST_OBJ_TYPE(uart_type, MP_QSTR_UART, MP_TYPE_FLAG_NONE, make_new, uart_make_new, locals_dict, &uart_locals);

// ---- machine.I2C / machine.SoftI2C: controller only, one host call per byte ----
// The bus time is charged as SCL clocks at `freq`: 10 for START + address, 9 per data byte.
// shortcut: SoftI2C is I2C on any two pins (no bit-banging, timeout= ignored); the bus model is byte level.

typedef struct {
    mp_obj_base_t base;
    int32_t scl, sda;
    uint32_t freq;
    uint32_t ns; // bus time not yet charged, below 1 µs
} i2c_obj_t;

static const mp_obj_type_t i2c_type;
static const mp_obj_type_t soft_i2c_type;

static mp_int_t pin_id(mp_obj_t o) {
    return mp_obj_is_type(o, &pin_type) ? ((pin_obj_t *)MP_OBJ_TO_PTR(o))->id : mp_obj_get_int(o);
}

static mp_obj_t i2c_make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    enum { ARG_id, ARG_scl, ARG_sda, ARG_freq, ARG_timeout };
    // I2C(id, *, scl, sda, freq); SoftI2C(scl, sda, *, freq, timeout). ESP32 defaults: bus 0 on 18/19, bus 1 on 25/26.
    static const mp_arg_t hw[] = {
        { MP_QSTR_id, MP_ARG_INT, { .u_int = 0 } },
        { MP_QSTR_scl, MP_ARG_KW_ONLY | MP_ARG_OBJ, { .u_rom_obj = MP_ROM_NONE } },
        { MP_QSTR_sda, MP_ARG_KW_ONLY | MP_ARG_OBJ, { .u_rom_obj = MP_ROM_NONE } },
        { MP_QSTR_freq, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = 400000 } },
        { MP_QSTR_timeout, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = 0 } },
    };
    static const mp_arg_t soft[] = { // parsed into a[1..]: SoftI2C takes no id
        { MP_QSTR_scl, MP_ARG_REQUIRED | MP_ARG_OBJ },
        { MP_QSTR_sda, MP_ARG_REQUIRED | MP_ARG_OBJ },
        { MP_QSTR_freq, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = 400000 } },
        { MP_QSTR_timeout, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = 0 } },
    };
    mp_arg_val_t a[MP_ARRAY_SIZE(hw)];
    if (type == &soft_i2c_type) {
        mp_arg_parse_all_kw_array(n_args, n_kw, args, MP_ARRAY_SIZE(soft), soft, a + 1);
    } else {
        mp_arg_parse_all_kw_array(n_args, n_kw, args, MP_ARRAY_SIZE(hw), hw, a);
        if (a[ARG_id].u_int != 0 && a[ARG_id].u_int != 1) {
            mp_raise_ValueError(MP_ERROR_TEXT("I2C(0) or I2C(1)"));
        }
    }
    if (a[ARG_freq].u_int <= 0) {
        mp_raise_ValueError(MP_ERROR_TEXT("freq must be positive"));
    }
    i2c_obj_t *self = mp_obj_malloc(i2c_obj_t, type);
    bool bus1 = type != &soft_i2c_type && a[ARG_id].u_int == 1;
    self->scl = a[ARG_scl].u_obj == mp_const_none ? (bus1 ? 25 : 18) : pin_id(a[ARG_scl].u_obj);
    self->sda = a[ARG_sda].u_obj == mp_const_none ? (bus1 ? 26 : 19) : pin_id(a[ARG_sda].u_obj);
    self->freq = a[ARG_freq].u_int;
    self->ns = 0;
    return MP_OBJ_FROM_PTR(self);
}

static void i2c_bus(i2c_obj_t *s, uint32_t clocks) {
    uint64_t ns = s->ns + (uint64_t)clocks * 1000000000u / s->freq;
    if (ns >= 1000) {
        hal_delay_us(ns / 1000);
    }
    s->ns = ns % 1000;
}

// START + address; on NACK the bus is released and false returned.
static bool i2c_begin(i2c_obj_t *s, mp_int_t addr, bool read) {
    i2c_bus(s, 10);
    if (hal_i2c_start(s->sda, s->scl, addr, read)) {
        return true;
    }
    hal_i2c_stop();
    return false;
}

static void i2c_begin_or_raise(i2c_obj_t *s, mp_int_t addr, bool read) {
    if (!i2c_begin(s, addr, read)) {
        mp_raise_OSError(MP_ENODEV);
    }
}

// Sends until the target NACKs; returns the bytes acknowledged.
static size_t i2c_send(i2c_obj_t *s, const uint8_t *b, size_t n) {
    size_t k = 0;
    for (; k < n; k++) {
        i2c_bus(s, 9);
        if (!hal_i2c_write(b[k])) {
            break;
        }
    }
    return k;
}

// ACKs every byte but the last.
static void i2c_recv(i2c_obj_t *s, uint8_t *b, size_t n) {
    for (size_t k = 0; k < n; k++) {
        i2c_bus(s, 9);
        b[k] = hal_i2c_read(k + 1 < n);
    }
}

static i2c_obj_t *i2c_self(mp_obj_t o) {
    return MP_OBJ_TO_PTR(o);
}

static mp_obj_t i2c_scan(mp_obj_t self) {
    mp_obj_t found = mp_obj_new_list(0, NULL);
    for (mp_int_t addr = 0x08; addr < 0x78; addr++) {
        if (i2c_begin(i2c_self(self), addr, false)) {
            hal_i2c_stop();
            mp_obj_list_append(found, MP_OBJ_NEW_SMALL_INT(addr));
        }
    }
    return found;
}

static mp_obj_t i2c_writeto(size_t n_args, const mp_obj_t *args) {
    i2c_obj_t *s = i2c_self(args[0]);
    mp_buffer_info_t b;
    mp_get_buffer_raise(args[2], &b, MP_BUFFER_READ);
    i2c_begin_or_raise(s, mp_obj_get_int(args[1]), false);
    size_t acked = i2c_send(s, b.buf, b.len);
    if (n_args < 4 || mp_obj_is_true(args[3]) || acked < b.len) {
        hal_i2c_stop();
    }
    return MP_OBJ_NEW_SMALL_INT(acked);
}

// readfrom(addr, nbytes, stop=True) -> bytes; readfrom_into(addr, buf, stop=True) -> None.
static mp_obj_t i2c_readfrom(size_t n_args, const mp_obj_t *args) {
    i2c_obj_t *s = i2c_self(args[0]);
    bool into = !mp_obj_is_int(args[2]);
    vstr_t v;
    mp_buffer_info_t b;
    if (into) {
        mp_get_buffer_raise(args[2], &b, MP_BUFFER_WRITE);
    } else {
        vstr_init_len(&v, mp_obj_get_int(args[2]));
        b.buf = v.buf, b.len = v.len;
    }
    i2c_begin_or_raise(s, mp_obj_get_int(args[1]), true);
    i2c_recv(s, b.buf, b.len);
    if (n_args < 4 || mp_obj_is_true(args[3])) {
        hal_i2c_stop();
    }
    return into ? mp_const_none : mp_obj_new_bytes_from_vstr(&v);
}

// writeto_mem / readfrom_mem / readfrom_mem_into(addr, memaddr, buf_or_n, *, addrsize=8):
// the memory address goes out MSB first, then the data, or a repeated START and the reads.
static mp_obj_t i2c_mem(bool read, size_t n_args, const mp_obj_t *pos, mp_map_t *kw) {
    enum { ARG_addr, ARG_memaddr, ARG_buf, ARG_addrsize };
    static const mp_arg_t allowed[] = {
        { MP_QSTR_addr, MP_ARG_REQUIRED | MP_ARG_INT },
        { MP_QSTR_memaddr, MP_ARG_REQUIRED | MP_ARG_INT },
        { MP_QSTR_buf, MP_ARG_REQUIRED | MP_ARG_OBJ },
        { MP_QSTR_addrsize, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = 8 } },
    };
    mp_arg_val_t a[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all(n_args - 1, pos + 1, kw, MP_ARRAY_SIZE(allowed), allowed, a);
    i2c_obj_t *s = i2c_self(pos[0]);
    mp_int_t size = a[ARG_addrsize].u_int;
    if (size <= 0 || size > 32 || size % 8) {
        mp_raise_ValueError(MP_ERROR_TEXT("invalid addrsize"));
    }
    uint8_t mem[4];
    size_t n_mem = size / 8;
    for (size_t i = 0; i < n_mem; i++) {
        mem[i] = a[ARG_memaddr].u_int >> (8 * (n_mem - 1 - i));
    }
    bool alloc = read && mp_obj_is_int(a[ARG_buf].u_obj);
    vstr_t v;
    mp_buffer_info_t b;
    if (alloc) {
        vstr_init_len(&v, mp_obj_get_int(a[ARG_buf].u_obj));
        b.buf = v.buf, b.len = v.len;
    } else {
        mp_get_buffer_raise(a[ARG_buf].u_obj, &b, read ? MP_BUFFER_WRITE : MP_BUFFER_READ);
    }
    i2c_begin_or_raise(s, a[ARG_addr].u_int, false);
    if (i2c_send(s, mem, n_mem) < n_mem) {
        hal_i2c_stop();
        mp_raise_OSError(MP_EIO);
    }
    if (read) {
        i2c_begin_or_raise(s, a[ARG_addr].u_int, true);
        i2c_recv(s, b.buf, b.len);
    } else {
        i2c_send(s, b.buf, b.len);
    }
    hal_i2c_stop();
    return alloc ? mp_obj_new_bytes_from_vstr(&v) : mp_const_none;
}

static mp_obj_t i2c_writeto_mem(size_t n_args, const mp_obj_t *pos, mp_map_t *kw) {
    return i2c_mem(false, n_args, pos, kw);
}

static mp_obj_t i2c_readfrom_mem(size_t n_args, const mp_obj_t *pos, mp_map_t *kw) {
    return i2c_mem(true, n_args, pos, kw);
}

static MP_DEFINE_CONST_FUN_OBJ_1(i2c_scan_obj, i2c_scan);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(i2c_writeto_obj, 3, 4, i2c_writeto);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(i2c_readfrom_obj, 3, 4, i2c_readfrom);
static MP_DEFINE_CONST_FUN_OBJ_KW(i2c_writeto_mem_obj, 4, i2c_writeto_mem);
static MP_DEFINE_CONST_FUN_OBJ_KW(i2c_readfrom_mem_obj, 4, i2c_readfrom_mem);
static const mp_rom_map_elem_t i2c_locals_table[] = {
    { MP_ROM_QSTR(MP_QSTR_scan), MP_ROM_PTR(&i2c_scan_obj) },
    { MP_ROM_QSTR(MP_QSTR_writeto), MP_ROM_PTR(&i2c_writeto_obj) },
    { MP_ROM_QSTR(MP_QSTR_readfrom), MP_ROM_PTR(&i2c_readfrom_obj) },
    { MP_ROM_QSTR(MP_QSTR_readfrom_into), MP_ROM_PTR(&i2c_readfrom_obj) },
    { MP_ROM_QSTR(MP_QSTR_writeto_mem), MP_ROM_PTR(&i2c_writeto_mem_obj) },
    { MP_ROM_QSTR(MP_QSTR_readfrom_mem), MP_ROM_PTR(&i2c_readfrom_mem_obj) },
    { MP_ROM_QSTR(MP_QSTR_readfrom_mem_into), MP_ROM_PTR(&i2c_readfrom_mem_obj) },
};
static MP_DEFINE_CONST_DICT(i2c_locals, i2c_locals_table);
static MP_DEFINE_CONST_OBJ_TYPE(i2c_type, MP_QSTR_I2C, MP_TYPE_FLAG_NONE, make_new, i2c_make_new, locals_dict, &i2c_locals);
static MP_DEFINE_CONST_OBJ_TYPE(soft_i2c_type, MP_QSTR_SoftI2C, MP_TYPE_FLAG_NONE, make_new, i2c_make_new, locals_dict, &i2c_locals);

// ---- machine.SPI(id, baudrate=, *, sck=, mosi=, miso=, firstbit=) and SoftSPI: byte level ----
// ESP32 defaults: SPI(1) on 14/13/12 (HSPI), SPI(2) on 18/23/19 (VSPI). The bus time (8 clocks
// per byte) is charged as a delay, as for I2C. polarity/phase/bits are accepted and ignored.

typedef struct {
    mp_obj_base_t base;
    mp_int_t sck, mosi, miso;
    uint32_t baud;
    bool lsb;
    uint64_t ns;
} spi_obj_t;

static const mp_obj_type_t spi_type;
static const mp_obj_type_t soft_spi_type;

static void spi_init_helper(spi_obj_t *s, size_t n_args, const mp_obj_t *pos, mp_map_t *kw) {
    enum { ARG_baudrate, ARG_polarity, ARG_phase, ARG_bits, ARG_firstbit, ARG_sck, ARG_mosi, ARG_miso };
    static const mp_arg_t allowed[] = {
        { MP_QSTR_baudrate, MP_ARG_INT, { .u_int = -1 } },
        { MP_QSTR_polarity, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = 0 } },
        { MP_QSTR_phase, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = 0 } },
        { MP_QSTR_bits, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = 8 } },
        { MP_QSTR_firstbit, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = -1 } },
        { MP_QSTR_sck, MP_ARG_KW_ONLY | MP_ARG_OBJ, { .u_rom_obj = MP_ROM_NONE } },
        { MP_QSTR_mosi, MP_ARG_KW_ONLY | MP_ARG_OBJ, { .u_rom_obj = MP_ROM_NONE } },
        { MP_QSTR_miso, MP_ARG_KW_ONLY | MP_ARG_OBJ, { .u_rom_obj = MP_ROM_NONE } },
    };
    mp_arg_val_t a[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all(n_args, pos, kw, MP_ARRAY_SIZE(allowed), allowed, a);
    if (a[ARG_bits].u_int != 8) {
        mp_raise_ValueError(MP_ERROR_TEXT("bits must be 8"));
    }
    if (a[ARG_baudrate].u_int == 0) {
        mp_raise_ValueError(MP_ERROR_TEXT("baudrate must be positive"));
    }
    if (a[ARG_baudrate].u_int > 0) {
        s->baud = a[ARG_baudrate].u_int;
    }
    if (a[ARG_firstbit].u_int >= 0) {
        s->lsb = a[ARG_firstbit].u_int == 1;
    }
    if (a[ARG_sck].u_obj != mp_const_none) {
        s->sck = pin_id(a[ARG_sck].u_obj);
    }
    if (a[ARG_mosi].u_obj != mp_const_none) {
        s->mosi = pin_id(a[ARG_mosi].u_obj);
    }
    if (a[ARG_miso].u_obj != mp_const_none) {
        s->miso = pin_id(a[ARG_miso].u_obj);
    }
}

static mp_obj_t spi_make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    spi_obj_t *s = mp_obj_malloc(spi_obj_t, type);
    mp_int_t id = 1;
    if (type == &spi_type) {
        mp_arg_check_num(n_args, n_kw, 1, 2, true);
        id = mp_obj_get_int(args[0]);
        if (id != 1 && id != 2) {
            mp_raise_ValueError(MP_ERROR_TEXT("SPI(1) or SPI(2)"));
        }
        args++, n_args--;
    }
    s->sck = id == 2 ? 18 : 14;
    s->mosi = id == 2 ? 23 : 13;
    s->miso = id == 2 ? 19 : 12;
    s->baud = 500000;
    s->lsb = false;
    s->ns = 0;
    mp_map_t kw;
    mp_map_init_fixed_table(&kw, n_kw, args + n_args);
    spi_init_helper(s, n_args, args, &kw);
    hal_pin_mode(s->sck, PIN_OUT);
    hal_pin_mode(s->mosi, PIN_OUT);
    return MP_OBJ_FROM_PTR(s);
}

static uint8_t rev8(uint8_t b) {
    uint8_t r = 0;
    for (int i = 0; i < 8; i++, b >>= 1) {
        r = r << 1 | (b & 1);
    }
    return r;
}

// Exchanges n bytes: out (or `fill` when NULL) is sent, in (if not NULL) gets what came back.
static void spi_xfer(spi_obj_t *s, const uint8_t *out, uint8_t fill, uint8_t *in, size_t n) {
    for (size_t i = 0; i < n; i++) {
        uint8_t b = out ? out[i] : fill;
        uint8_t r = hal_spi_transfer(s->sck, s->mosi, s->miso, s->lsb ? rev8(b) : b);
        if (in) {
            in[i] = s->lsb ? rev8(r) : r;
        }
    }
    s->ns += (uint64_t)n * 8 * 1000000000u / s->baud;
    if (s->ns >= 1000) {
        hal_delay_us(s->ns / 1000);
        s->ns %= 1000;
    }
}

static mp_obj_t spi_init(size_t n_args, const mp_obj_t *pos, mp_map_t *kw) {
    spi_init_helper(MP_OBJ_TO_PTR(pos[0]), n_args - 1, pos + 1, kw);
    return mp_const_none;
}
static mp_obj_t spi_deinit(mp_obj_t self) {
    return mp_const_none;
}
static mp_obj_t spi_write(mp_obj_t self, mp_obj_t buf) {
    mp_buffer_info_t b;
    mp_get_buffer_raise(buf, &b, MP_BUFFER_READ);
    spi_xfer(MP_OBJ_TO_PTR(self), b.buf, 0, NULL, b.len);
    return mp_const_none;
}
static mp_obj_t spi_read(size_t n_args, const mp_obj_t *args) {
    vstr_t v;
    vstr_init_len(&v, mp_obj_get_int(args[1]));
    spi_xfer(MP_OBJ_TO_PTR(args[0]), NULL, n_args > 2 ? mp_obj_get_int(args[2]) : 0, (uint8_t *)v.buf, v.len);
    return mp_obj_new_bytes_from_vstr(&v);
}
static mp_obj_t spi_readinto(size_t n_args, const mp_obj_t *args) {
    mp_buffer_info_t b;
    mp_get_buffer_raise(args[1], &b, MP_BUFFER_WRITE);
    spi_xfer(MP_OBJ_TO_PTR(args[0]), NULL, n_args > 2 ? mp_obj_get_int(args[2]) : 0, b.buf, b.len);
    return mp_const_none;
}
static mp_obj_t spi_write_readinto(mp_obj_t self, mp_obj_t wbuf, mp_obj_t rbuf) {
    mp_buffer_info_t w, r;
    mp_get_buffer_raise(wbuf, &w, MP_BUFFER_READ);
    mp_get_buffer_raise(rbuf, &r, MP_BUFFER_WRITE);
    if (w.len != r.len) {
        mp_raise_ValueError(MP_ERROR_TEXT("buffers must be the same length"));
    }
    spi_xfer(MP_OBJ_TO_PTR(self), w.buf, 0, r.buf, w.len);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_KW(spi_init_obj, 1, spi_init);
static MP_DEFINE_CONST_FUN_OBJ_1(spi_deinit_obj, spi_deinit);
static MP_DEFINE_CONST_FUN_OBJ_2(spi_write_obj, spi_write);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(spi_read_obj, 2, 3, spi_read);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(spi_readinto_obj, 2, 3, spi_readinto);
static MP_DEFINE_CONST_FUN_OBJ_3(spi_write_readinto_obj, spi_write_readinto);
static const mp_rom_map_elem_t spi_locals_table[] = {
    { MP_ROM_QSTR(MP_QSTR_init), MP_ROM_PTR(&spi_init_obj) },
    { MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&spi_deinit_obj) },
    { MP_ROM_QSTR(MP_QSTR_write), MP_ROM_PTR(&spi_write_obj) },
    { MP_ROM_QSTR(MP_QSTR_read), MP_ROM_PTR(&spi_read_obj) },
    { MP_ROM_QSTR(MP_QSTR_readinto), MP_ROM_PTR(&spi_readinto_obj) },
    { MP_ROM_QSTR(MP_QSTR_write_readinto), MP_ROM_PTR(&spi_write_readinto_obj) },
    { MP_ROM_QSTR(MP_QSTR_MSB), MP_ROM_INT(0) },
    { MP_ROM_QSTR(MP_QSTR_LSB), MP_ROM_INT(1) },
};
static MP_DEFINE_CONST_DICT(spi_locals, spi_locals_table);
static MP_DEFINE_CONST_OBJ_TYPE(spi_type, MP_QSTR_SPI, MP_TYPE_FLAG_NONE, make_new, spi_make_new, locals_dict, &spi_locals);
static MP_DEFINE_CONST_OBJ_TYPE(soft_spi_type, MP_QSTR_SoftSPI, MP_TYPE_FLAG_NONE, make_new, spi_make_new, locals_dict, &spi_locals);

// ---- machine.PWM(pin, freq=5000, duty_u16=32768 | duty_ns=...): one host PWM pin each ----

typedef struct {
    mp_obj_base_t base;
    mp_int_t id;
    uint32_t period_ns, high_ns;
} pwm_obj_t;

static void pwm_apply(pwm_obj_t *s) {
    hal_pwm_write(s->id, s->period_ns, s->high_ns > s->period_ns ? s->period_ns : s->high_ns);
}

// init(*, freq, duty_u16, duty_ns): a duty set as a fraction keeps it when freq changes.
static void pwm_init_helper(pwm_obj_t *s, size_t n_args, const mp_obj_t *pos, mp_map_t *kw) {
    enum { ARG_freq, ARG_duty_u16, ARG_duty_ns };
    static const mp_arg_t allowed[] = {
        { MP_QSTR_freq, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = -1 } },
        { MP_QSTR_duty_u16, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = -1 } },
        { MP_QSTR_duty_ns, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = -1 } },
    };
    mp_arg_val_t a[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all(n_args, pos, kw, MP_ARRAY_SIZE(allowed), allowed, a);
    if (a[ARG_freq].u_int == 0 || a[ARG_freq].u_int > 40000000) {
        mp_raise_ValueError(MP_ERROR_TEXT("freq out of range"));
    }
    if (a[ARG_freq].u_int > 0) {
        uint32_t old = s->period_ns;
        s->period_ns = 1000000000u / a[ARG_freq].u_int;
        s->high_ns = old ? (uint32_t)((uint64_t)s->high_ns * s->period_ns / old) : 0;
    }
    if (a[ARG_duty_u16].u_int >= 0) {
        s->high_ns = (uint64_t)MIN(a[ARG_duty_u16].u_int, 65535) * s->period_ns / 65535;
    }
    if (a[ARG_duty_ns].u_int >= 0) {
        s->high_ns = a[ARG_duty_ns].u_int;
    }
    pwm_apply(s);
}

static mp_obj_t pwm_make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    mp_arg_check_num(n_args, n_kw, 1, 1, true);
    pwm_obj_t *s = mp_obj_malloc(pwm_obj_t, type);
    s->id = mp_obj_is_type(args[0], &pin_type) ? ((pin_obj_t *)MP_OBJ_TO_PTR(args[0]))->id : mp_obj_get_int(args[0]);
    s->period_ns = 200000; // 5 kHz, half duty: the ESP32 port's defaults
    s->high_ns = 100000;
    hal_pin_mode(s->id, PIN_OUT);
    mp_map_t kw;
    mp_map_init_fixed_table(&kw, n_kw, args + n_args);
    pwm_init_helper(s, 0, NULL, &kw);
    return MP_OBJ_FROM_PTR(s);
}

static mp_obj_t pwm_init(size_t n_args, const mp_obj_t *pos, mp_map_t *kw) {
    pwm_init_helper(MP_OBJ_TO_PTR(pos[0]), n_args - 1, pos + 1, kw);
    return mp_const_none;
}
static mp_obj_t pwm_deinit(mp_obj_t self) {
    pwm_obj_t *s = MP_OBJ_TO_PTR(self);
    s->high_ns = 0;
    pwm_apply(s);
    return mp_const_none;
}
static mp_obj_t pwm_freq(size_t n_args, const mp_obj_t *args) {
    pwm_obj_t *s = MP_OBJ_TO_PTR(args[0]);
    if (n_args == 1) {
        return mp_obj_new_int(1000000000u / s->period_ns);
    }
    mp_map_elem_t kw = { MP_OBJ_NEW_QSTR(MP_QSTR_freq), args[1] };
    mp_map_t m = { .all_keys_are_qstrs = 1, .is_fixed = 1, .is_ordered = 1, .used = 1, .alloc = 1, .table = &kw };
    pwm_init_helper(s, 0, NULL, &m);
    return mp_const_none;
}
static mp_obj_t pwm_duty_u16(size_t n_args, const mp_obj_t *args) {
    pwm_obj_t *s = MP_OBJ_TO_PTR(args[0]);
    if (n_args == 1) {
        return mp_obj_new_int((uint64_t)s->high_ns * 65535 / s->period_ns);
    }
    s->high_ns = (uint64_t)MIN(MAX(mp_obj_get_int(args[1]), 0), 65535) * s->period_ns / 65535;
    pwm_apply(s);
    return mp_const_none;
}
static mp_obj_t pwm_duty_ns(size_t n_args, const mp_obj_t *args) {
    pwm_obj_t *s = MP_OBJ_TO_PTR(args[0]);
    if (n_args == 1) {
        return mp_obj_new_int(s->high_ns);
    }
    s->high_ns = MAX(mp_obj_get_int(args[1]), 0);
    pwm_apply(s);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_KW(pwm_init_obj, 1, pwm_init);
static MP_DEFINE_CONST_FUN_OBJ_1(pwm_deinit_obj, pwm_deinit);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(pwm_freq_obj, 1, 2, pwm_freq);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(pwm_duty_u16_obj, 1, 2, pwm_duty_u16);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(pwm_duty_ns_obj, 1, 2, pwm_duty_ns);
static const mp_rom_map_elem_t pwm_locals_table[] = {
    { MP_ROM_QSTR(MP_QSTR_init), MP_ROM_PTR(&pwm_init_obj) },
    { MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&pwm_deinit_obj) },
    { MP_ROM_QSTR(MP_QSTR_freq), MP_ROM_PTR(&pwm_freq_obj) },
    { MP_ROM_QSTR(MP_QSTR_duty_u16), MP_ROM_PTR(&pwm_duty_u16_obj) },
    { MP_ROM_QSTR(MP_QSTR_duty_ns), MP_ROM_PTR(&pwm_duty_ns_obj) },
};
static MP_DEFINE_CONST_DICT(pwm_locals, pwm_locals_table);
static MP_DEFINE_CONST_OBJ_TYPE(pwm_type, MP_QSTR_PWM, MP_TYPE_FLAG_NONE, make_new, pwm_make_new, locals_dict, &pwm_locals);

// ---- machine.Timer: board timers (hal timer_set), callbacks as soft IRQs ----

typedef struct {
    mp_obj_base_t base;
    mp_int_t id;
} timer_obj_t;

static mp_obj_t timer_init(size_t n_args, const mp_obj_t *pos, mp_map_t *kw) {
    enum { ARG_mode, ARG_callback, ARG_period, ARG_freq };
    static const mp_arg_t allowed[] = {
        { MP_QSTR_mode, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = 1 } },
        { MP_QSTR_callback, MP_ARG_KW_ONLY | MP_ARG_OBJ, { .u_rom_obj = MP_ROM_NONE } },
        { MP_QSTR_period, MP_ARG_KW_ONLY | MP_ARG_INT, { .u_int = -1 } },
        { MP_QSTR_freq, MP_ARG_KW_ONLY | MP_ARG_OBJ, { .u_rom_obj = MP_ROM_NONE } },
    };
    mp_arg_val_t a[MP_ARRAY_SIZE(allowed)];
    mp_arg_parse_all(n_args - 1, pos + 1, kw, MP_ARRAY_SIZE(allowed), allowed, a);
    timer_obj_t *self = MP_OBJ_TO_PTR(pos[0]);
    int64_t period_us = a[ARG_freq].u_obj != mp_const_none
        ? (int64_t)(1e6f / mp_obj_get_float(a[ARG_freq].u_obj))
        : (int64_t)a[ARG_period].u_int * 1000;
    if (period_us <= 0) {
        mp_raise_ValueError(MP_ERROR_TEXT("period"));
    }
    irq_set(IRQ_PIN_SLOTS + self->id, a[ARG_callback].u_obj, pos[0]);
    hal_timer_set(self->id, period_us, a[ARG_mode].u_int == 1, IRQ_PIN_SLOTS + self->id);
    return mp_const_none;
}
static mp_obj_t timer_deinit(mp_obj_t self_in) {
    timer_obj_t *self = MP_OBJ_TO_PTR(self_in);
    hal_timer_set(self->id, 0, 0, 0);
    irq_set(IRQ_PIN_SLOTS + self->id, mp_const_none, mp_const_none);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_KW(timer_init_obj, 1, timer_init);
static MP_DEFINE_CONST_FUN_OBJ_1(timer_deinit_obj, timer_deinit);
static const mp_rom_map_elem_t timer_locals_table[] = {
    { MP_ROM_QSTR(MP_QSTR_init), MP_ROM_PTR(&timer_init_obj) },
    { MP_ROM_QSTR(MP_QSTR_deinit), MP_ROM_PTR(&timer_deinit_obj) },
    { MP_ROM_QSTR(MP_QSTR_ONE_SHOT), MP_ROM_INT(0) },
    { MP_ROM_QSTR(MP_QSTR_PERIODIC), MP_ROM_INT(1) },
};
static MP_DEFINE_CONST_DICT(timer_locals, timer_locals_table);

// Timer(id, **init_kw): ids 0..3 like the ESP32's hardware timers.
static mp_obj_t timer_make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    mp_arg_check_num(n_args, n_kw, 1, 1, true);
    mp_int_t id = mp_obj_get_int(args[0]);
    if (id < 0 || id >= IRQ_TIMERS) {
        mp_raise_ValueError(MP_ERROR_TEXT("invalid timer"));
    }
    timer_obj_t *self = mp_obj_malloc(timer_obj_t, type);
    self->id = id;
    if (n_kw > 0) {
        mp_map_t kw;
        mp_map_init_fixed_table(&kw, n_kw, args + n_args);
        mp_obj_t pos = MP_OBJ_FROM_PTR(self);
        timer_init(1, &pos, &kw);
    }
    return MP_OBJ_FROM_PTR(self);
}
static MP_DEFINE_CONST_OBJ_TYPE(timer_type, MP_QSTR_Timer, MP_TYPE_FLAG_NONE, make_new, timer_make_new, locals_dict, &timer_locals);

// machine.lightsleep([ms]): the board draws its sleep current; pin and timer handlers still run
// (any interrupt ends an untimed one). machine.deepsleep([ms]): off, then a fresh boot.
// shortcut: no wake-source configuration (esp32.wake_on_ext0…) and no machine.reset_cause();
// add them when sketches need to tell a cold boot from a wake.
static mp_obj_t machine_lightsleep(size_t n, const mp_obj_t *args) {
    hal_sleep(1);
    if (n > 0) {
        sleep_us((int64_t)mp_obj_get_int(args[0]) * 1000);
    } else {
        hal_wait_irq(-1);
        mp_handle_pending(MP_HANDLE_PENDING_CALLBACKS_AND_EXCEPTIONS);
    }
    hal_sleep(0);
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(machine_lightsleep_obj, 0, 1, machine_lightsleep);
static mp_obj_t machine_deepsleep(size_t n, const mp_obj_t *args) {
    hal_sleep(1);
    hal_deep_sleep(n > 0 ? (int64_t)mp_obj_get_int(args[0]) * 1000 : INT64_MAX / 2);
    return mp_const_none; // not reached: the board boots afresh
}
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(machine_deepsleep_obj, 0, 1, machine_deepsleep);

static const mp_rom_map_elem_t machine_globals_table[] = {
    { MP_ROM_QSTR(MP_QSTR___name__), MP_ROM_QSTR(MP_QSTR_machine) },
    { MP_ROM_QSTR(MP_QSTR_Pin), MP_ROM_PTR(&pin_type) },
    { MP_ROM_QSTR(MP_QSTR_ADC), MP_ROM_PTR(&adc_type) },
    { MP_ROM_QSTR(MP_QSTR_UART), MP_ROM_PTR(&uart_type) },
    { MP_ROM_QSTR(MP_QSTR_I2C), MP_ROM_PTR(&i2c_type) },
    { MP_ROM_QSTR(MP_QSTR_SoftI2C), MP_ROM_PTR(&soft_i2c_type) },
    { MP_ROM_QSTR(MP_QSTR_PWM), MP_ROM_PTR(&pwm_type) },
    { MP_ROM_QSTR(MP_QSTR_SPI), MP_ROM_PTR(&spi_type) },
    { MP_ROM_QSTR(MP_QSTR_SoftSPI), MP_ROM_PTR(&soft_spi_type) },
    { MP_ROM_QSTR(MP_QSTR_Timer), MP_ROM_PTR(&timer_type) },
    { MP_ROM_QSTR(MP_QSTR_lightsleep), MP_ROM_PTR(&machine_lightsleep_obj) },
    { MP_ROM_QSTR(MP_QSTR_deepsleep), MP_ROM_PTR(&machine_deepsleep_obj) },
};
static MP_DEFINE_CONST_DICT(machine_globals, machine_globals_table);
const mp_obj_module_t lt_machine_module = { .base = { &mp_type_module }, .globals = (mp_obj_dict_t *)&machine_globals };
MP_REGISTER_MODULE(MP_QSTR_machine, lt_machine_module);

// ---- network.WLAN + espnow.ESPNow + socket: ESP-NOW, and UDP over the simulated access point ----

#define ESPNOW_MAX_DATA 250
#define ESPNOW_MAX_PEERS 20
// shortcut: recv() polls every 250 µs, so a frame is seen up to 250 µs after it arrives.
#define RECV_POLL_US 250

static bool wlan_on, espnow_on;
static uint8_t peers[ESPNOW_MAX_PEERS][6];
static int n_peers;

static void radio_update(void) {
    hal_radio_active(wlan_on && espnow_on);
}

static mp_obj_t flag_property(size_t n_args, const mp_obj_t *args, bool *flag) {
    if (n_args > 1) {
        *flag = mp_obj_is_true(args[1]);
        radio_update();
    }
    return mp_obj_new_bool(*flag);
}

static const mp_obj_type_t wlan_type;
static const mp_obj_base_t wlan_obj = { &wlan_type };

static mp_obj_t wlan_make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    mp_arg_check_num(n_args, n_kw, 0, 1, false);
    return MP_OBJ_FROM_PTR(&wlan_obj); // STA and AP share the one radio
}
static mp_obj_t wlan_active(size_t n_args, const mp_obj_t *args) {
    return flag_property(n_args, args, &wlan_on);
}
// config('mac') reads the MAC; keyword settings (channel=..., txpower=...) are accepted and ignored.
static mp_obj_t wlan_config(size_t n_args, const mp_obj_t *args, mp_map_t *kw) {
    if (n_args == 2) {
        if (mp_obj_str_get_qstr(args[1]) != MP_QSTR_mac) {
            mp_raise_ValueError(MP_ERROR_TEXT("unknown config param"));
        }
        uint8_t mac[6];
        hal_radio_mac(mac);
        return mp_obj_new_bytes(mac, 6);
    }
    return mp_const_none;
}
// connect(ssid, key) joins the one simulated access point whatever the credentials.
static mp_obj_t wlan_connect(size_t n_args, const mp_obj_t *args, mp_map_t *kw) {
    hal_wifi_connect(1);
    return mp_const_none;
}
static mp_obj_t wlan_disconnect(mp_obj_t self) {
    hal_wifi_connect(0);
    return mp_const_none;
}
static mp_obj_t wlan_isconnected(mp_obj_t self) {
    return mp_obj_new_bool(hal_wifi_status() == 3);
}
static mp_obj_t ip_str(uint32_t ip) {
    vstr_t v;
    vstr_init(&v, 16);
    for (int i = 0; i < 4; ++i) {
        vstr_printf(&v, i ? ".%u" : "%u", (unsigned)(ip >> (8 * i) & 0xff));
    }
    return mp_obj_new_str_from_vstr(&v);
}
// ifconfig() -> (ip, netmask, gateway, dns); 0.0.0.0 until joined.
static mp_obj_t wlan_ifconfig(size_t n_args, const mp_obj_t *args) {
    mp_obj_t t[4] = { ip_str((uint32_t)hal_wifi_ip()), mp_obj_new_str("255.255.255.0", 13),
                      mp_obj_new_str("192.168.4.1", 11), mp_obj_new_str("192.168.4.1", 11) };
    return mp_obj_new_tuple(4, t);
}
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(wlan_active_obj, 1, 2, wlan_active);
static MP_DEFINE_CONST_FUN_OBJ_KW(wlan_config_obj, 1, wlan_config);
static MP_DEFINE_CONST_FUN_OBJ_KW(wlan_connect_obj, 1, wlan_connect);
static MP_DEFINE_CONST_FUN_OBJ_1(wlan_disconnect_obj, wlan_disconnect);
static MP_DEFINE_CONST_FUN_OBJ_1(wlan_isconnected_obj, wlan_isconnected);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(wlan_ifconfig_obj, 1, 2, wlan_ifconfig);
static const mp_rom_map_elem_t wlan_locals_table[] = {
    { MP_ROM_QSTR(MP_QSTR_active), MP_ROM_PTR(&wlan_active_obj) },
    { MP_ROM_QSTR(MP_QSTR_config), MP_ROM_PTR(&wlan_config_obj) },
    { MP_ROM_QSTR(MP_QSTR_connect), MP_ROM_PTR(&wlan_connect_obj) },
    { MP_ROM_QSTR(MP_QSTR_disconnect), MP_ROM_PTR(&wlan_disconnect_obj) },
    { MP_ROM_QSTR(MP_QSTR_isconnected), MP_ROM_PTR(&wlan_isconnected_obj) },
    { MP_ROM_QSTR(MP_QSTR_ifconfig), MP_ROM_PTR(&wlan_ifconfig_obj) },
};
static MP_DEFINE_CONST_DICT(wlan_locals, wlan_locals_table);
static MP_DEFINE_CONST_OBJ_TYPE(wlan_type, MP_QSTR_WLAN, MP_TYPE_FLAG_NONE, make_new, wlan_make_new, locals_dict, &wlan_locals);

static const mp_rom_map_elem_t network_globals_table[] = {
    { MP_ROM_QSTR(MP_QSTR___name__), MP_ROM_QSTR(MP_QSTR_network) },
    { MP_ROM_QSTR(MP_QSTR_WLAN), MP_ROM_PTR(&wlan_type) },
    { MP_ROM_QSTR(MP_QSTR_STA_IF), MP_ROM_INT(0) },
    { MP_ROM_QSTR(MP_QSTR_AP_IF), MP_ROM_INT(1) },
};
static MP_DEFINE_CONST_DICT(network_globals, network_globals_table);
const mp_obj_module_t lt_network_module = { .base = { &mp_type_module }, .globals = (mp_obj_dict_t *)&network_globals };
MP_REGISTER_MODULE(MP_QSTR_network, lt_network_module);

static const mp_obj_type_t espnow_type;
static const mp_obj_base_t espnow_obj = { &espnow_type };

static mp_obj_t espnow_make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    mp_arg_check_num(n_args, n_kw, 0, 0, false);
    return MP_OBJ_FROM_PTR(&espnow_obj); // a singleton, as on the ESP32
}
static mp_obj_t espnow_active(size_t n_args, const mp_obj_t *args) {
    return flag_property(n_args, args, &espnow_on);
}

static const uint8_t *mac_arg(mp_obj_t mac) {
    mp_buffer_info_t b;
    mp_get_buffer_raise(mac, &b, MP_BUFFER_READ);
    if (b.len != 6) {
        mp_raise_ValueError(MP_ERROR_TEXT("invalid MAC address"));
    }
    return b.buf;
}
static int peer_index(const uint8_t *mac) {
    for (int i = 0; i < n_peers; ++i) {
        if (memcmp(peers[i], mac, 6) == 0) {
            return i;
        }
    }
    return -1;
}
static mp_obj_t espnow_add_peer(size_t n_args, const mp_obj_t *args) {
    const uint8_t *mac = mac_arg(args[1]);
    if (peer_index(mac) >= 0) {
        mp_raise_msg(&mp_type_OSError, MP_ERROR_TEXT("ESP_ERR_ESPNOW_EXIST"));
    }
    if (n_peers == ESPNOW_MAX_PEERS) {
        mp_raise_msg(&mp_type_OSError, MP_ERROR_TEXT("ESP_ERR_ESPNOW_FULL"));
    }
    memcpy(peers[n_peers++], mac, 6);
    return mp_const_none;
}
static mp_obj_t espnow_del_peer(mp_obj_t self, mp_obj_t mac_obj) {
    int i = peer_index(mac_arg(mac_obj));
    if (i < 0) {
        mp_raise_msg(&mp_type_OSError, MP_ERROR_TEXT("ESP_ERR_ESPNOW_NOT_FOUND"));
    }
    memmove(peers[i], peers[i + 1], (size_t)(--n_peers - i) * 6);
    return mp_const_none;
}

// send(mac, msg[, sync]) or send(msg) to every peer: True if broadcast or every peer acknowledged.
// shortcut: send never blocks for the ACK; the frame and its ACK still occupy the channel.
static mp_obj_t espnow_send(size_t n_args, const mp_obj_t *args) {
    if (!(wlan_on && espnow_on)) {
        mp_raise_msg(&mp_type_OSError, MP_ERROR_TEXT("ESP_ERR_ESPNOW_NOT_INIT"));
    }
    mp_obj_t msg = n_args == 2 ? args[1] : args[2];
    mp_buffer_info_t b;
    mp_get_buffer_raise(msg, &b, MP_BUFFER_READ);
    if (b.len > ESPNOW_MAX_DATA) {
        mp_raise_ValueError(MP_ERROR_TEXT("msg too long"));
    }
    if (n_args == 2 || args[1] == mp_const_none) {
        bool all = true;
        for (int i = 0; i < n_peers; ++i) {
            all &= hal_radio_send(peers[i], b.buf, b.len) != 0;
        }
        return mp_obj_new_bool(all);
    }
    const uint8_t *mac = mac_arg(args[1]);
    if (peer_index(mac) < 0) {
        mp_raise_msg(&mp_type_OSError, MP_ERROR_TEXT("ESP_ERR_ESPNOW_NOT_FOUND"));
    }
    return mp_obj_new_bool(hal_radio_send(mac, b.buf, b.len) != 0);
}

// recv([timeout_ms]) -> [mac, msg], or [None, None] on timeout (default 300 s, < 0: forever).
static mp_obj_t espnow_recv(size_t n_args, const mp_obj_t *args) {
    mp_int_t timeout_ms = n_args > 1 && args[1] != mp_const_none ? mp_obj_get_int(args[1]) : 300000;
    int64_t start = hal_micros();
    mp_obj_t pair[2] = { mp_const_none, mp_const_none };
    while (hal_radio_available() < 0) {
        int64_t left = (int64_t)timeout_ms * 1000 - (hal_micros() - start);
        if (timeout_ms >= 0 && left <= 0) {
            return mp_obj_new_list(2, pair);
        }
        hal_delay_us(timeout_ms < 0 || left > RECV_POLL_US ? RECV_POLL_US : left);
    }
    uint8_t frame[6 + ESPNOW_MAX_DATA];
    int32_t n = hal_radio_recv(frame, sizeof frame);
    pair[0] = mp_obj_new_bytes(frame, 6);
    pair[1] = mp_obj_new_bytes(frame + 6, n);
    return mp_obj_new_list(2, pair);
}
static mp_obj_t espnow_any(mp_obj_t self) {
    return mp_obj_new_bool(hal_radio_available() >= 0);
}
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(espnow_active_obj, 1, 2, espnow_active);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(espnow_add_peer_obj, 2, 2, espnow_add_peer);
static MP_DEFINE_CONST_FUN_OBJ_2(espnow_del_peer_obj, espnow_del_peer);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(espnow_send_obj, 2, 4, espnow_send);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(espnow_recv_obj, 1, 2, espnow_recv);
static MP_DEFINE_CONST_FUN_OBJ_1(espnow_any_obj, espnow_any);
static const mp_rom_map_elem_t espnow_locals_table[] = {
    { MP_ROM_QSTR(MP_QSTR_active), MP_ROM_PTR(&espnow_active_obj) },
    { MP_ROM_QSTR(MP_QSTR_add_peer), MP_ROM_PTR(&espnow_add_peer_obj) },
    { MP_ROM_QSTR(MP_QSTR_del_peer), MP_ROM_PTR(&espnow_del_peer_obj) },
    { MP_ROM_QSTR(MP_QSTR_send), MP_ROM_PTR(&espnow_send_obj) },
    { MP_ROM_QSTR(MP_QSTR_recv), MP_ROM_PTR(&espnow_recv_obj) },
    { MP_ROM_QSTR(MP_QSTR_irecv), MP_ROM_PTR(&espnow_recv_obj) },
    { MP_ROM_QSTR(MP_QSTR_any), MP_ROM_PTR(&espnow_any_obj) },
};
static MP_DEFINE_CONST_DICT(espnow_locals, espnow_locals_table);
static MP_DEFINE_CONST_OBJ_TYPE(espnow_type, MP_QSTR_ESPNow, MP_TYPE_FLAG_NONE, make_new, espnow_make_new, locals_dict, &espnow_locals);

static const mp_rom_map_elem_t espnow_globals_table[] = {
    { MP_ROM_QSTR(MP_QSTR___name__), MP_ROM_QSTR(MP_QSTR_espnow) },
    { MP_ROM_QSTR(MP_QSTR_ESPNow), MP_ROM_PTR(&espnow_type) },
    { MP_ROM_QSTR(MP_QSTR_MAX_DATA_LEN), MP_ROM_INT(ESPNOW_MAX_DATA) },
};
static MP_DEFINE_CONST_DICT(espnow_globals, espnow_globals_table);
const mp_obj_module_t lt_espnow_module = { .base = { &mp_type_module }, .globals = (mp_obj_dict_t *)&espnow_globals };
MP_REGISTER_MODULE(MP_QSTR_espnow, lt_espnow_module);

// socket: UDP datagrams only (SOCK_DGRAM), addresses as ('a.b.c.d', port) tuples.
typedef struct {
    mp_obj_base_t base;
    int32_t port; // 0 until bound or first sendto
    int64_t timeout_us; // < 0: block forever
} sock_obj_t;
static int32_t next_ephemeral = 49152;

static mp_obj_t sock_make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    mp_arg_check_num(n_args, n_kw, 0, 3, false);
    if (n_args > 1 && mp_obj_get_int(args[1]) != 2) {
        mp_raise_OSError(MP_EOPNOTSUPP); // only SOCK_DGRAM
    }
    sock_obj_t *self = mp_obj_malloc(sock_obj_t, type);
    self->port = 0;
    self->timeout_us = -1;
    return MP_OBJ_FROM_PTR(self);
}
static int32_t parse_ip(mp_obj_t str) {
    const char *p = mp_obj_str_get_str(str);
    uint32_t ip = 0;
    for (int i = 0; i < 4; ++i) {
        uint32_t part = 0;
        const char *start = p;
        while (*p >= '0' && *p <= '9') {
            part = part * 10 + (uint32_t)(*p++ - '0');
        }
        if (p == start || part > 255 || *p != (i < 3 ? '.' : 0)) {
            mp_raise_ValueError(MP_ERROR_TEXT("invalid IPv4 address"));
        }
        ip |= part << (8 * i);
        p += i < 3;
    }
    return (int32_t)ip;
}
static void addr_arg(mp_obj_t addr, int32_t *ip, int32_t *port) {
    size_t n;
    mp_obj_t *items;
    mp_obj_get_array(addr, &n, &items);
    if (n != 2) {
        mp_raise_TypeError(MP_ERROR_TEXT("address must be (host, port)"));
    }
    *ip = parse_ip(items[0]);
    *port = mp_obj_get_int(items[1]);
}
static mp_obj_t sock_bind(mp_obj_t self_in, mp_obj_t addr) {
    sock_obj_t *self = MP_OBJ_TO_PTR(self_in);
    int32_t ip, port;
    addr_arg(addr, &ip, &port);
    self->port = port;
    hal_udp_bind(port, 1);
    return mp_const_none;
}
static mp_obj_t sock_sendto(mp_obj_t self_in, mp_obj_t data, mp_obj_t addr) {
    sock_obj_t *self = MP_OBJ_TO_PTR(self_in);
    int32_t ip, port;
    addr_arg(addr, &ip, &port);
    if (self->port == 0) {
        self->port = next_ephemeral++;
        hal_udp_bind(self->port, 1);
    }
    mp_buffer_info_t b;
    mp_get_buffer_raise(data, &b, MP_BUFFER_READ);
    if (hal_udp_send(ip, port, self->port, b.buf, b.len) == 0) {
        mp_raise_OSError(MP_EHOSTUNREACH); // not joined to the access point
    }
    return mp_obj_new_int(b.len);
}
// recvfrom(bufsize) -> (bytes, (ip, port)); waits per settimeout().
static mp_obj_t sock_recvfrom(mp_obj_t self_in, mp_obj_t size_in) {
    sock_obj_t *self = MP_OBJ_TO_PTR(self_in);
    int64_t start = hal_micros();
    while (self->port == 0 || hal_udp_available(self->port) < 0) {
        int64_t left = self->timeout_us - (hal_micros() - start);
        if (self->timeout_us >= 0 && left <= 0) {
            mp_raise_OSError(self->timeout_us == 0 ? MP_EAGAIN : MP_ETIMEDOUT);
        }
        hal_delay_us(self->timeout_us < 0 || left > RECV_POLL_US ? RECV_POLL_US : left);
    }
    mp_int_t cap = mp_obj_get_int(size_in);
    uint8_t frame[6 + 1472];
    int32_t n = hal_udp_recv(self->port, frame, 6 + (cap < 1472 ? cap : 1472));
    uint32_t ip;
    memcpy(&ip, frame, 4);
    mp_obj_t addr[2] = { ip_str(ip), mp_obj_new_int(frame[4] << 8 | frame[5]) };
    mp_obj_t pair[2] = { mp_obj_new_bytes(frame + 6, n), mp_obj_new_tuple(2, addr) };
    return mp_obj_new_tuple(2, pair);
}
static mp_obj_t sock_recv(mp_obj_t self_in, mp_obj_t size_in) {
    mp_obj_t pair = sock_recvfrom(self_in, size_in);
    return ((mp_obj_tuple_t *)MP_OBJ_TO_PTR(pair))->items[0];
}
static mp_obj_t sock_settimeout(mp_obj_t self_in, mp_obj_t t) {
    sock_obj_t *self = MP_OBJ_TO_PTR(self_in);
    self->timeout_us = t == mp_const_none ? -1 : (int64_t)(mp_obj_get_float(t) * 1e6);
    return mp_const_none;
}
static mp_obj_t sock_setblocking(mp_obj_t self_in, mp_obj_t flag) {
    return sock_settimeout(self_in, mp_obj_is_true(flag) ? mp_const_none : MP_OBJ_NEW_SMALL_INT(0));
}
// setsockopt(SOL_SOCKET, SO_BROADCAST/SO_REUSEADDR, v): accepted, broadcast always works.
static mp_obj_t sock_setsockopt(size_t n_args, const mp_obj_t *args) {
    return mp_const_none;
}
static mp_obj_t sock_close(mp_obj_t self_in) {
    sock_obj_t *self = MP_OBJ_TO_PTR(self_in);
    if (self->port) {
        hal_udp_bind(self->port, 0);
        self->port = 0;
    }
    return mp_const_none;
}
static MP_DEFINE_CONST_FUN_OBJ_2(sock_bind_obj, sock_bind);
static MP_DEFINE_CONST_FUN_OBJ_3(sock_sendto_obj, sock_sendto);
static MP_DEFINE_CONST_FUN_OBJ_2(sock_recvfrom_obj, sock_recvfrom);
static MP_DEFINE_CONST_FUN_OBJ_2(sock_recv_obj, sock_recv);
static MP_DEFINE_CONST_FUN_OBJ_2(sock_settimeout_obj, sock_settimeout);
static MP_DEFINE_CONST_FUN_OBJ_2(sock_setblocking_obj, sock_setblocking);
static MP_DEFINE_CONST_FUN_OBJ_VAR_BETWEEN(sock_setsockopt_obj, 4, 4, sock_setsockopt);
static MP_DEFINE_CONST_FUN_OBJ_1(sock_close_obj, sock_close);
static const mp_rom_map_elem_t sock_locals_table[] = {
    { MP_ROM_QSTR(MP_QSTR_bind), MP_ROM_PTR(&sock_bind_obj) },
    { MP_ROM_QSTR(MP_QSTR_sendto), MP_ROM_PTR(&sock_sendto_obj) },
    { MP_ROM_QSTR(MP_QSTR_recvfrom), MP_ROM_PTR(&sock_recvfrom_obj) },
    { MP_ROM_QSTR(MP_QSTR_recv), MP_ROM_PTR(&sock_recv_obj) },
    { MP_ROM_QSTR(MP_QSTR_settimeout), MP_ROM_PTR(&sock_settimeout_obj) },
    { MP_ROM_QSTR(MP_QSTR_setblocking), MP_ROM_PTR(&sock_setblocking_obj) },
    { MP_ROM_QSTR(MP_QSTR_setsockopt), MP_ROM_PTR(&sock_setsockopt_obj) },
    { MP_ROM_QSTR(MP_QSTR_close), MP_ROM_PTR(&sock_close_obj) },
};
static MP_DEFINE_CONST_DICT(sock_locals, sock_locals_table);
static MP_DEFINE_CONST_OBJ_TYPE(sock_type, MP_QSTR_socket, MP_TYPE_FLAG_NONE, make_new, sock_make_new, locals_dict, &sock_locals);

static const mp_rom_map_elem_t socket_globals_table[] = {
    { MP_ROM_QSTR(MP_QSTR___name__), MP_ROM_QSTR(MP_QSTR_socket) },
    { MP_ROM_QSTR(MP_QSTR_socket), MP_ROM_PTR(&sock_type) },
    { MP_ROM_QSTR(MP_QSTR_AF_INET), MP_ROM_INT(2) },
    { MP_ROM_QSTR(MP_QSTR_SOCK_DGRAM), MP_ROM_INT(2) },
    { MP_ROM_QSTR(MP_QSTR_SOL_SOCKET), MP_ROM_INT(1) },
    { MP_ROM_QSTR(MP_QSTR_SO_REUSEADDR), MP_ROM_INT(4) },
    { MP_ROM_QSTR(MP_QSTR_SO_BROADCAST), MP_ROM_INT(32) },
};
static MP_DEFINE_CONST_DICT(socket_globals, socket_globals_table);
const mp_obj_module_t lt_socket_module = { .base = { &mp_type_module }, .globals = (mp_obj_dict_t *)&socket_globals };
MP_REGISTER_MODULE(MP_QSTR_socket, lt_socket_module);
