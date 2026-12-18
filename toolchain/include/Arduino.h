// Clean-room Arduino-compatible API for fast mode (sketch compiled to wasm32, run in wasmi).
// Written from the public Arduino language reference; no Arduino core source was used.
// Every call that touches the outside world is a host import in module "hal".
#pragma once
#include <stdint.h>
#include <stddef.h>
#include <math.h>

#define HAL_IMPORT(name) __attribute__((import_module("hal"), import_name(#name)))
extern "C" {
HAL_IMPORT(pin_mode) void __hal_pin_mode(int32_t pin, int32_t mode);
HAL_IMPORT(digital_write) void __hal_digital_write(int32_t pin, int32_t value);
HAL_IMPORT(digital_read) int32_t __hal_digital_read(int32_t pin);
HAL_IMPORT(analog_read) int32_t __hal_analog_read(int32_t pin);
HAL_IMPORT(analog_write) void __hal_analog_write(int32_t pin, int32_t value);
HAL_IMPORT(delay_us) void __hal_delay_us(int64_t us);
HAL_IMPORT(micros) int64_t __hal_micros(void);
HAL_IMPORT(uart_begin) void __hal_uart_begin(int32_t port, int32_t baud);
HAL_IMPORT(uart_write) void __hal_uart_write(int32_t port, const void* ptr, int32_t len);
HAL_IMPORT(uart_available) int32_t __hal_uart_available(int32_t port);
HAL_IMPORT(uart_read) int32_t __hal_uart_read(int32_t port);
HAL_IMPORT(i2c_start) int32_t __hal_i2c_start(int32_t sda, int32_t scl, int32_t addr, int32_t read);
HAL_IMPORT(i2c_write) int32_t __hal_i2c_write(int32_t byte);
HAL_IMPORT(i2c_read) int32_t __hal_i2c_read(int32_t ack);
HAL_IMPORT(i2c_stop) void __hal_i2c_stop(void);
HAL_IMPORT(attach_interrupt) void __hal_attach_interrupt(int32_t pin, int32_t mode, void (*fn)(void));
HAL_IMPORT(irq_enable) void __hal_irq_enable(int32_t on);
HAL_IMPORT(pwm_write) void __hal_pwm_write(int32_t pin, int32_t period_ns, int32_t high_ns);
HAL_IMPORT(sleep) void __hal_sleep(int32_t on);
HAL_IMPORT(deep_sleep) void __hal_deep_sleep(int64_t us);
HAL_IMPORT(wait_irq) void __hal_wait_irq(int64_t us);
HAL_IMPORT(wifi_connect) void __hal_wifi_connect(int32_t on);
HAL_IMPORT(wifi_status) int32_t __hal_wifi_status(void);
HAL_IMPORT(wifi_ip) int32_t __hal_wifi_ip(void);
HAL_IMPORT(udp_bind) void __hal_udp_bind(int32_t port, int32_t on);
HAL_IMPORT(udp_send) int32_t __hal_udp_send(int32_t ip, int32_t port, int32_t from, const void* ptr, int32_t len);
HAL_IMPORT(udp_available) int32_t __hal_udp_available(int32_t port);
HAL_IMPORT(udp_recv) int32_t __hal_udp_recv(int32_t port, void* ptr, int32_t cap);

// Sketch entry points get C linkage so the host can find them by name.
void setup(void);
void loop(void);
void* memcpy(void* d, const void* s, size_t n);
void* memset(void* d, int c, size_t n);
void* memmove(void* d, const void* s, size_t n);
int memcmp(const void* a, const void* b, size_t n);
size_t strlen(const char* s);
}

#define HIGH 1
#define LOW 0
#define CHANGE 1
#define FALLING 2
#define RISING 3
#define INPUT 0
#define OUTPUT 1
#define INPUT_PULLUP 2
#ifdef ESP32
#define LED_BUILTIN 2
#else
#define LED_BUILTIN 13
#endif
#ifdef ARDUINO_AVR_MEGA2560
// Mega 2560 variant: D0–D53, then A0–A15.
#define A0 54
#define A1 55
#define A2 56
#define A3 57
#define A4 58
#define A5 59
#define A6 60
#define A7 61
#define A8 62
#define A9 63
#define A10 64
#define A11 65
#define A12 66
#define A13 67
#define A14 68
#define A15 69
static const uint8_t SDA = 20, SCL = 21;
// External interrupts INT0–INT5 on D2, D3, D21, D20, D19, D18.
#define digitalPinToInterrupt(p) ((p) == 2 ? 0 : (p) == 3 ? 1 : (p) >= 18 && (p) <= 21 ? 23 - (p) : -1)
inline int __interrupt_pin(uint8_t n) { return n < 2 ? 2 + n : n < 6 ? 23 - n : -1; }
#elif defined(ESP32)
// ESP32 (Arduino-ESP32 numbering): pins are GPIO numbers; every GPIO can interrupt.
static const uint8_t SDA = 21, SCL = 22;
#define digitalPinToInterrupt(p) (p)
inline int __interrupt_pin(uint8_t n) { return n < 40 ? n : -1; }
#define A0 36
#define A3 39
#define A4 32
#define A5 33
#define A6 34
#define A7 35
#define A10 4
#define A11 0
#define A12 2
#define A13 15
#define A14 13
#define A15 12
#define A16 14
#define A17 27
#define A18 25
#define A19 26
#else
// UNO/Nano: D0–D13, then A0–A5; A6/A7 exist on the Nano only (analog input only).
static const uint8_t SDA = 18, SCL = 19; // A4, A5
#define digitalPinToInterrupt(p) ((p) == 2 ? 0 : (p) == 3 ? 1 : -1)
inline int __interrupt_pin(uint8_t n) { return n < 2 ? 2 + n : -1; }
#define A0 14
#define A1 15
#define A2 16
#define A3 17
#define A4 18
#define A5 19
#define A6 20
#define A7 21
#endif
#define DEC 10
#define HEX 16
#define BIN 2
#define OCT 8
#define PROGMEM
#define pgm_read_byte(p) (*(const uint8_t*)(p))
#define F(s) (s)
#define PI 3.1415926535897932384626433832795

typedef uint8_t byte;
typedef bool boolean;

inline void pinMode(uint8_t pin, uint8_t mode) { __hal_pin_mode(pin, mode); }
inline void digitalWrite(uint8_t pin, uint8_t value) { __hal_digital_write(pin, value); }
inline int digitalRead(uint8_t pin) { return __hal_digital_read(pin); }
inline int analogRead(uint8_t pin) { return __hal_analog_read(pin); }
inline void analogWrite(uint8_t pin, int value) { __hal_analog_write(pin, value); }
// External interrupt `n` (see digitalPinToInterrupt); the handler runs between host calls.
// LOW is taken as FALLING (fires once per falling edge, not again while the pin stays low).
inline void attachInterrupt(uint8_t n, void (*fn)(), int mode) {
  int pin = __interrupt_pin(n);
  if (pin >= 0) __hal_attach_interrupt(pin, mode == LOW ? FALLING : mode, fn);
}
inline void detachInterrupt(uint8_t n) {
  int pin = __interrupt_pin(n);
  if (pin >= 0) __hal_attach_interrupt(pin, 0xff, nullptr);
}
inline void interrupts() { __hal_irq_enable(1); }
inline void noInterrupts() { __hal_irq_enable(0); }
inline unsigned long micros() { return (unsigned long)__hal_micros(); }
inline unsigned long millis() { return (unsigned long)(__hal_micros() / 1000); }

// shiftOut/shiftIn: bit-banged, clock pulsed high then low per bit (Arduino reference).
#define LSBFIRST 0
#define MSBFIRST 1
inline void shiftOut(uint8_t data, uint8_t clock, uint8_t order, uint8_t value) {
  for (uint8_t i = 0; i < 8; i++) {
    digitalWrite(data, (order == LSBFIRST ? value >> i : value >> (7 - i)) & 1);
    digitalWrite(clock, HIGH);
    digitalWrite(clock, LOW);
  }
}
inline uint8_t shiftIn(uint8_t data, uint8_t clock, uint8_t order) {
  uint8_t value = 0;
  for (uint8_t i = 0; i < 8; i++) {
    digitalWrite(clock, HIGH);
    if (digitalRead(data)) value |= order == LSBFIRST ? 1 << i : 1 << (7 - i);
    digitalWrite(clock, LOW);
  }
  return value;
}
// pulseIn: length in µs of the next pulse at `state` on `pin` (polled), 0 after `timeout` µs.
inline unsigned long pulseIn(uint8_t pin, uint8_t state, unsigned long timeout = 1000000UL) {
  unsigned long start = micros();
  while (digitalRead(pin) == state) if (micros() - start >= timeout) return 0;
  while (digitalRead(pin) != state) if (micros() - start >= timeout) return 0;
  unsigned long t0 = micros();
  while (digitalRead(pin) == state) if (micros() - start >= timeout) return 0;
  return micros() - t0;
}
inline unsigned long pulseInLong(uint8_t pin, uint8_t state, unsigned long timeout = 1000000UL) { return pulseIn(pin, state, timeout); }

// tone(): one square wave at a time, as on the AVR core.
inline uint8_t __tone_pin = 0xff;
inline int64_t __tone_end = 0; // micros() at which a timed tone stops; 0 = until noTone()
inline void noTone(uint8_t pin) {
  if (pin != __tone_pin) return;
  __hal_pwm_write(pin, 0, 0);
  __tone_pin = 0xff;
  __tone_end = 0;
}
inline void tone(uint8_t pin, unsigned int hz, unsigned long ms = 0) {
  if (__tone_pin != 0xff && __tone_pin != pin) return;
  if (hz == 0) { __tone_pin = pin; noTone(pin); return; }
  int32_t period = (int32_t)(1000000000u / hz);
  __hal_pwm_write(pin, period, period / 2);
  __tone_pin = pin;
  __tone_end = ms ? __hal_micros() + (int64_t)ms * 1000 : 0;
}
// shortcut: a timed tone stops only inside delay()/delayMicroseconds(), so a busy loop keeps it
// playing; move the end time to the host if a sketch needs it.
inline void __wait_us(int64_t us) {
  if (__tone_end) {
    int64_t left = __tone_end - __hal_micros();
    if (left <= us) {
      if (left > 0) { __hal_delay_us(left); us -= left; }
      noTone(__tone_pin);
    }
  }
  __hal_delay_us(us);
}
inline void delay(unsigned long ms) { __wait_us((int64_t)ms * 1000); }
inline void delayMicroseconds(unsigned int us) { __wait_us(us); }

// T(a)/U(b): a prvalue conditional has the common type; `a < b ? a : b` would be T& when T == U.
template <class T, class U> inline auto min(T a, U b) -> decltype(a < b ? T(a) : U(b)) { return a < b ? a : b; }
template <class T, class U> inline auto max(T a, U b) -> decltype(a > b ? T(a) : U(b)) { return a > b ? a : b; }
template <class T> inline T abs(T x) { return x < 0 ? -x : x; }
template <class T, class L, class H> inline T constrain(T x, L lo, H hi) { return x < lo ? lo : (x > hi ? hi : x); }
inline long map(long x, long in_min, long in_max, long out_min, long out_max) {
  return (x - in_min) * (out_max - out_min) / (in_max - in_min) + out_min;
}
long random(long max);
long random(long min, long max);
void randomSeed(unsigned long seed);

// Formatted output shared by Serial, Wire and the display libraries (Arduino's Print API).
// Subclasses override write(uint8_t), and the buffer write when they can send it at once.
class Print;
// A value that prints itself (IPAddress).
class Printable {
 public:
  virtual size_t printTo(Print& p) const = 0;
};
class Print {
 public:
  virtual size_t write(uint8_t) { return 0; }
  virtual size_t write(const uint8_t* buf, size_t n) {
    size_t k = 0;
    while (n--) k += write(*buf++);
    return k;
  }
  size_t write(const char* s) { return write((const uint8_t*)s, strlen(s)); }
  size_t write(int b) { return write((uint8_t)b); } // write(0) is not a null string
  size_t print(const char* s) { return write(s); }
  size_t print(char c) { return write((uint8_t)c); }
  size_t print(long v, int base = DEC);
  size_t print(unsigned long v, int base = DEC);
  size_t print(int v, int base = DEC) { return print((long)v, base); }
  size_t print(unsigned int v, int base = DEC) { return print((unsigned long)v, base); }
  size_t print(unsigned char v, int base = DEC) { return print((unsigned long)v, base); }
  size_t print(double v, int digits = 2);
  size_t print(const Printable& v) { return v.printTo(*this); }
  size_t println() { return write("\r\n"); }
  template <class T> size_t println(T v) { size_t n = print(v); return n + println(); }
  template <class T> size_t println(T v, int fmt) { size_t n = print(v, fmt); return n + println(); }
};

// One hardware UART; port 0 (`Serial`) is also the serial monitor. Writes do not block.
class HardwareSerial : public Print {
  int32_t port_;

 public:
  constexpr explicit HardwareSerial(int32_t port) : port_(port) {}
  void begin(unsigned long baud) { __hal_uart_begin(port_, (int32_t)baud); }
  void end() { __hal_uart_begin(port_, 0); }
  int available() { return __hal_uart_available(port_); }
  int read() { return __hal_uart_read(port_); }
  void flush() {}
  explicit operator bool() const { return true; }
  using Print::write;
  size_t write(uint8_t b) override { __hal_uart_write(port_, &b, 1); return 1; }
  size_t write(const uint8_t* buf, size_t n) override { __hal_uart_write(port_, buf, (int32_t)n); return n; }
};
extern HardwareSerial Serial;
#ifdef ARDUINO_AVR_MEGA2560
extern HardwareSerial Serial1, Serial2, Serial3;
#endif

#ifdef ESP32
#include <FreeRTOS.h> // Arduino-ESP32 sketches use FreeRTOS without including it

// ESP-IDF sleep API (esp_sleep.h), timer wake-up only. Light sleep ends at the timer or at
// any interrupt; deep sleep powers the chip off and boots it afresh (setup() runs again).
// shortcut: no ext0/ext1/touch wake sources and no esp_sleep_get_wakeup_cause(); add them
// when a sketch must tell a cold boot from a wake.
typedef int esp_err_t;
#define ESP_OK 0
inline int64_t __esp_sleep_us = -1;
inline esp_err_t esp_sleep_enable_timer_wakeup(uint64_t us) { __esp_sleep_us = (int64_t)us; return ESP_OK; }
inline esp_err_t esp_light_sleep_start() {
  __hal_sleep(1);
  __hal_wait_irq(__esp_sleep_us);
  __hal_sleep(0);
  return ESP_OK;
}
[[noreturn]] inline void esp_deep_sleep_start() {
  __hal_sleep(1);
  __hal_deep_sleep(__esp_sleep_us < 0 ? INT64_MAX / 2 : __esp_sleep_us);
  __builtin_unreachable(); // the board boots afresh
}
[[noreturn]] inline void esp_deep_sleep(uint64_t us) {
  esp_sleep_enable_timer_wakeup(us);
  esp_deep_sleep_start();
}
#endif
