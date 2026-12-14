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
static mp_obj_t time_sleep(mp_obj_t s) {
    hal_delay_us((int64_t)(mp_obj_get_float(s) * 1e6f));
    return mp_const_none;
}
static mp_obj_t time_sleep_ms(mp_obj_t ms) {
    hal_delay_us((int64_t)mp_obj_get_int(ms) * 1000);
    return mp_const_none;
}
static mp_obj_t time_sleep_us(mp_obj_t us) {
    hal_delay_us(mp_obj_get_int(us));
    return mp_const_none;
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
};
static MP_DEFINE_CONST_DICT(pin_locals, pin_locals_table);
static MP_DEFINE_CONST_OBJ_TYPE(pin_type, MP_QSTR_Pin, MP_TYPE_FLAG_NONE, make_new, pin_make_new, locals_dict, &pin_locals);

static mp_obj_t adc_make_new(const mp_obj_type_t *type, size_t n_args, size_t n_kw, const mp_obj_t *args) {
    mp_arg_check_num(n_args, n_kw, 1, 1, false);
    pin_obj_t *self = mp_obj_malloc(pin_obj_t, type);
    self->id = mp_obj_is_type(args[0], &pin_type) ? ((pin_obj_t *)MP_OBJ_TO_PTR(args[0]))->id : mp_obj_get_int(args[0]);
    return MP_OBJ_FROM_PTR(self);
}
// shortcut: assumes the host's 10-bit reading; scale per board once the ESP32 profile exists.
static mp_obj_t adc_read_u16(mp_obj_t self) {
    int32_t raw = hal_analog_read(((pin_obj_t *)MP_OBJ_TO_PTR(self))->id);
    return MP_OBJ_NEW_SMALL_INT(raw * 65535 / 1023);
}
static MP_DEFINE_CONST_FUN_OBJ_1(adc_read_u16_obj, adc_read_u16);
static const mp_rom_map_elem_t adc_locals_table[] = {
    { MP_ROM_QSTR(MP_QSTR_read_u16), MP_ROM_PTR(&adc_read_u16_obj) },
};
static MP_DEFINE_CONST_DICT(adc_locals, adc_locals_table);
static MP_DEFINE_CONST_OBJ_TYPE(adc_type, MP_QSTR_ADC, MP_TYPE_FLAG_NONE, make_new, adc_make_new, locals_dict, &adc_locals);

static const mp_rom_map_elem_t machine_globals_table[] = {
    { MP_ROM_QSTR(MP_QSTR___name__), MP_ROM_QSTR(MP_QSTR_machine) },
    { MP_ROM_QSTR(MP_QSTR_Pin), MP_ROM_PTR(&pin_type) },
    { MP_ROM_QSTR(MP_QSTR_ADC), MP_ROM_PTR(&adc_type) },
};
static MP_DEFINE_CONST_DICT(machine_globals, machine_globals_table);
const mp_obj_module_t lt_machine_module = { .base = { &mp_type_module }, .globals = (mp_obj_dict_t *)&machine_globals };
MP_REGISTER_MODULE(MP_QSTR_machine, lt_machine_module);
