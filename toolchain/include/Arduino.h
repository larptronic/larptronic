// Clean-room Arduino-compatible API for fast mode (sketch compiled to wasm32, run in wasmi).
// Written from the public Arduino language reference; no Arduino core source was used.
// Every call that touches the outside world is a host import in module "hal".
#pragma once
#include <stdint.h>
#include <stddef.h>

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
#define INPUT 0
#define OUTPUT 1
#define INPUT_PULLUP 2
#define LED_BUILTIN 13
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
#else
// UNO/Nano: D0–D13, then A0–A5; A6/A7 exist on the Nano only (analog input only).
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
#define F(s) (s)
#define PI 3.1415926535897932384626433832795

typedef uint8_t byte;
typedef bool boolean;

inline void pinMode(uint8_t pin, uint8_t mode) { __hal_pin_mode(pin, mode); }
inline void digitalWrite(uint8_t pin, uint8_t value) { __hal_digital_write(pin, value); }
inline int digitalRead(uint8_t pin) { return __hal_digital_read(pin); }
inline int analogRead(uint8_t pin) { return __hal_analog_read(pin); }
inline void analogWrite(uint8_t pin, int value) { __hal_analog_write(pin, value); }
inline unsigned long micros() { return (unsigned long)__hal_micros(); }
inline unsigned long millis() { return (unsigned long)(__hal_micros() / 1000); }
inline void delay(unsigned long ms) { __hal_delay_us((int64_t)ms * 1000); }
inline void delayMicroseconds(unsigned int us) { __hal_delay_us(us); }

template <class T, class U> inline auto min(T a, U b) -> decltype(a < b ? a : b) { return a < b ? a : b; }
template <class T, class U> inline auto max(T a, U b) -> decltype(a > b ? a : b) { return a > b ? a : b; }
template <class T> inline T abs(T x) { return x < 0 ? -x : x; }
template <class T, class L, class H> inline T constrain(T x, L lo, H hi) { return x < lo ? lo : (x > hi ? hi : x); }
inline long map(long x, long in_min, long in_max, long out_min, long out_max) {
  return (x - in_min) * (out_max - out_min) / (in_max - in_min) + out_min;
}
long random(long max);
long random(long min, long max);
void randomSeed(unsigned long seed);

// One hardware UART; port 0 (`Serial`) is also the serial monitor. Writes do not block.
class HardwareSerial {
  int32_t port_;

 public:
  constexpr explicit HardwareSerial(int32_t port) : port_(port) {}
  void begin(unsigned long baud) { __hal_uart_begin(port_, (int32_t)baud); }
  void end() { __hal_uart_begin(port_, 0); }
  int available() { return __hal_uart_available(port_); }
  int read() { return __hal_uart_read(port_); }
  void flush() {}
  explicit operator bool() const { return true; }
  size_t write(uint8_t b) { __hal_uart_write(port_, &b, 1); return 1; }
  size_t write(const char* s) { size_t n = strlen(s); __hal_uart_write(port_, s, (int32_t)n); return n; }
  size_t print(const char* s) { return write(s); }
  size_t print(char c) { return write((uint8_t)c); }
  size_t print(long v, int base = DEC);
  size_t print(unsigned long v, int base = DEC);
  size_t print(int v, int base = DEC) { return print((long)v, base); }
  size_t print(unsigned int v, int base = DEC) { return print((unsigned long)v, base); }
  size_t print(unsigned char v, int base = DEC) { return print((unsigned long)v, base); }
  size_t print(double v, int digits = 2);
  size_t println() { return write("\r\n"); }
  template <class T> size_t println(T v) { size_t n = print(v); return n + println(); }
  template <class T> size_t println(T v, int fmt) { size_t n = print(v, fmt); return n + println(); }
};
extern HardwareSerial Serial;
#ifdef ARDUINO_AVR_MEGA2560
extern HardwareSerial Serial1, Serial2, Serial3;
#endif
