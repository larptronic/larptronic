// Clean-room subset of the FreeRTOS API as Arduino-ESP32 sketches use it (fast mode only),
// written from the public FreeRTOS reference. The board schedules the tasks (crates/mcu-fast):
// priorities, 1 ms tick round-robin, blocking. Queues and semaphores are implemented here on
// top of two kernel calls: wait on an address (with timeout) and signal it.
// Two cores: xTaskCreatePinnedToCore pins a task, xTaskCreate lets either core run it.
// shortcut: no priority inheritance, no task
// notifications, suspend/resume or software timers; memory is never freed (vTaskDelete,
// vQueueDelete). Add them when a sketch needs them.
#pragma once
#include <Arduino.h>

extern "C" {
HAL_IMPORT(task_create) int32_t __hal_task_create(void (*fn)(void*), void* arg, void* sp, int32_t prio, int32_t core);
HAL_IMPORT(core_id) int32_t __hal_core_id(void);
HAL_IMPORT(task_delete) void __hal_task_delete(int32_t handle);
HAL_IMPORT(task_yield) void __hal_task_yield(void);
HAL_IMPORT(rtos_wait) int32_t __hal_rtos_wait(const void* addr, int64_t timeout_us);
HAL_IMPORT(rtos_signal) void __hal_rtos_signal(const void* addr);
}

typedef int BaseType_t;
typedef unsigned UBaseType_t;
typedef uint32_t TickType_t;
typedef uint32_t StackType_t;
typedef void (*TaskFunction_t)(void*);
typedef void* TaskHandle_t; // handle number (1-based), as a pointer

#define pdTRUE 1
#define pdFALSE 0
#define pdPASS 1
#define pdFAIL 0
#define errQUEUE_FULL 0
#define errQUEUE_EMPTY 0
#define portMAX_DELAY ((TickType_t)0xffffffffu)
#define configTICK_RATE_HZ 1000
#define portTICK_PERIOD_MS 1
#define portTICK_RATE_MS portTICK_PERIOD_MS
#define pdMS_TO_TICKS(ms) ((TickType_t)(ms))
#define tskIDLE_PRIORITY 0
#define configMAX_PRIORITIES 25
#define tskNO_AFFINITY 0x7fffffff
#define portNUM_PROCESSORS 2

// Task stacks and queue storage: a bump allocator (nothing is freed).
inline void* __lt_rtos_alloc(size_t n) {
  alignas(16) static uint8_t arena[96 * 1024];
  static size_t used = 0;
  n = (n + 15) & ~(size_t)15;
  if (n > sizeof arena - used) return nullptr;
  used += n;
  return arena + used - n;
}

// ---- tasks ----

inline BaseType_t xTaskCreatePinnedToCore(TaskFunction_t fn, const char*, uint32_t stack_bytes, void* arg, UBaseType_t prio, TaskHandle_t* out, BaseType_t core) {
  uint8_t* stack = (uint8_t*)__lt_rtos_alloc(stack_bytes);
  if (!stack) return pdFAIL;
  int32_t h = __hal_task_create(fn, arg, stack + ((stack_bytes + 15) & ~15u), (int32_t)prio, (int32_t)core);
  if (out) *out = (TaskHandle_t)(intptr_t)h;
  return pdPASS;
}
inline BaseType_t xTaskCreate(TaskFunction_t fn, const char* name, uint32_t stack_bytes, void* arg, UBaseType_t prio, TaskHandle_t* out) {
  return xTaskCreatePinnedToCore(fn, name, stack_bytes, arg, prio, out, tskNO_AFFINITY);
}
inline void vTaskDelete(TaskHandle_t h) { __hal_task_delete((int32_t)(intptr_t)h); }
inline void vTaskDelay(TickType_t ticks) { __hal_delay_us((int64_t)ticks * 1000); }
inline TickType_t xTaskGetTickCount() { return (TickType_t)(__hal_micros() / 1000); }
inline TickType_t xTaskGetTickCountFromISR() { return xTaskGetTickCount(); }
// Blocks until *last + inc and moves *last on: a fixed period whatever the loop body costs.
inline void vTaskDelayUntil(TickType_t* last, TickType_t inc) {
  *last += inc;
  int32_t left = (int32_t)(*last - xTaskGetTickCount());
  if (left > 0) vTaskDelay((TickType_t)left);
}
inline BaseType_t xTaskDelayUntil(TickType_t* last, TickType_t inc) { vTaskDelayUntil(last, inc); return pdTRUE; }
inline void taskYIELD() { __hal_task_yield(); }
inline BaseType_t xPortGetCoreID() { return __hal_core_id(); }
#define portYIELD_FROM_ISR(...) ((void)0)

// Critical sections mask interrupts and task switches (no nesting count).
typedef struct { int unused; } portMUX_TYPE;
#define portMUX_INITIALIZER_UNLOCKED {0}
#define portENTER_CRITICAL(mux) __hal_irq_enable(0)
#define portEXIT_CRITICAL(mux) __hal_irq_enable(1)
#define portENTER_CRITICAL_ISR(mux) ((void)0)
#define portEXIT_CRITICAL_ISR(mux) ((void)0)
#define taskENTER_CRITICAL(mux) portENTER_CRITICAL(mux)
#define taskEXIT_CRITICAL(mux) portEXIT_CRITICAL(mux)

// ---- queues (copy-in, copy-out ring buffers); semaphores are queues of 0-byte items ----

struct __lt_queue {
  uint32_t item, len, head, count;
  uint8_t* buf;
  // Wait addresses: `count` for "items arrived", `len` for "space freed".
};
typedef __lt_queue* QueueHandle_t;
typedef QueueHandle_t SemaphoreHandle_t;

inline QueueHandle_t xQueueCreate(UBaseType_t len, UBaseType_t item) {
  auto* q = (__lt_queue*)__lt_rtos_alloc(sizeof(__lt_queue) + len * item);
  if (!q) return nullptr;
  *q = {item, len, 0, 0, (uint8_t*)(q + 1)};
  return q;
}

// Microseconds left before the deadline of a `ticks` timeout begun at `start_us` (-1: forever).
inline int64_t __lt_left(TickType_t ticks, int64_t start_us) {
  if (ticks == portMAX_DELAY) return -1;
  int64_t left = start_us + (int64_t)ticks * 1000 - __hal_micros();
  return left > 0 ? left : 0;
}

inline BaseType_t __lt_queue_put(QueueHandle_t q, const void* item, TickType_t ticks, bool front) {
  int64_t start = __hal_micros();
  while (q->count == q->len) {
    int64_t left = __lt_left(ticks, start);
    if (left == 0 || !__hal_rtos_wait(&q->len, left)) return errQUEUE_FULL;
  }
  uint32_t slot = front ? (q->head = (q->head + q->len - 1) % q->len) : (q->head + q->count) % q->len;
  memcpy(q->buf + slot * q->item, item, q->item);
  q->count++;
  __hal_rtos_signal(&q->count);
  return pdTRUE;
}

inline BaseType_t __lt_queue_get(QueueHandle_t q, void* out, TickType_t ticks, bool peek) {
  int64_t start = __hal_micros();
  while (q->count == 0) {
    int64_t left = __lt_left(ticks, start);
    if (left == 0 || !__hal_rtos_wait(&q->count, left)) return pdFALSE;
  }
  if (out) memcpy(out, q->buf + q->head * q->item, q->item);
  if (!peek) {
    q->head = (q->head + 1) % q->len;
    q->count--;
    __hal_rtos_signal(&q->len);
  }
  return pdTRUE;
}

inline BaseType_t xQueueSend(QueueHandle_t q, const void* item, TickType_t ticks) { return __lt_queue_put(q, item, ticks, false); }
inline BaseType_t xQueueSendToBack(QueueHandle_t q, const void* item, TickType_t ticks) { return __lt_queue_put(q, item, ticks, false); }
inline BaseType_t xQueueSendToFront(QueueHandle_t q, const void* item, TickType_t ticks) { return __lt_queue_put(q, item, ticks, true); }
inline BaseType_t xQueueReceive(QueueHandle_t q, void* out, TickType_t ticks) { return __lt_queue_get(q, out, ticks, false); }
inline BaseType_t xQueuePeek(QueueHandle_t q, void* out, TickType_t ticks) { return __lt_queue_get(q, out, ticks, true); }
inline BaseType_t xQueueSendFromISR(QueueHandle_t q, const void* item, BaseType_t* woken) {
  if (woken) *woken = pdFALSE;
  return __lt_queue_put(q, item, 0, false);
}
inline BaseType_t xQueueReceiveFromISR(QueueHandle_t q, void* out, BaseType_t* woken) {
  if (woken) *woken = pdFALSE;
  return __lt_queue_get(q, out, 0, false);
}
inline UBaseType_t uxQueueMessagesWaiting(QueueHandle_t q) { return q->count; }
inline UBaseType_t uxQueueSpacesAvailable(QueueHandle_t q) { return q->len - q->count; }
inline BaseType_t xQueueReset(QueueHandle_t q) {
  q->head = q->count = 0;
  __hal_rtos_signal(&q->len);
  return pdPASS;
}
inline void vQueueDelete(QueueHandle_t) {}

inline SemaphoreHandle_t xSemaphoreCreateCounting(UBaseType_t max, UBaseType_t initial) {
  QueueHandle_t q = xQueueCreate(max, 0);
  if (q) q->count = initial;
  return q;
}
inline SemaphoreHandle_t xSemaphoreCreateBinary() { return xSemaphoreCreateCounting(1, 0); }
// shortcut: a plain binary semaphore, given; no owner, recursion or priority inheritance.
inline SemaphoreHandle_t xSemaphoreCreateMutex() { return xSemaphoreCreateCounting(1, 1); }
inline BaseType_t xSemaphoreTake(SemaphoreHandle_t s, TickType_t ticks) { return __lt_queue_get(s, nullptr, ticks, false); }
inline BaseType_t xSemaphoreGive(SemaphoreHandle_t s) { return __lt_queue_put(s, nullptr, 0, false); }
inline BaseType_t xSemaphoreTakeFromISR(SemaphoreHandle_t s, BaseType_t* woken) { return xQueueReceiveFromISR(s, nullptr, woken); }
inline BaseType_t xSemaphoreGiveFromISR(SemaphoreHandle_t s, BaseType_t* woken) { return xQueueSendFromISR(s, nullptr, woken); }
inline UBaseType_t uxSemaphoreGetCount(SemaphoreHandle_t s) { return s->count; }
inline void vSemaphoreDelete(SemaphoreHandle_t) {}
