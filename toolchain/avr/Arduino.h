// Clean-room Arduino-compatible API for accurate mode: an ATmega328P (Uno pinout) built with
// avr-gcc and run instruction by instruction. Written from the public Arduino language reference
// and the ATmega328P datasheet; no Arduino core source was used. Same API as the fast-mode header
// (toolchain/include/Arduino.h), plus attachInterrupt.
#pragma once
#include <avr/interrupt.h>
#include <avr/io.h>
#include <avr/pgmspace.h>
#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

extern "C" {
void setup(void);
void loop(void);
}

#define HIGH 1
#define LOW 0
#define INPUT 0
#define OUTPUT 1
#define INPUT_PULLUP 2
#define CHANGE 1
#define FALLING 2
#define RISING 3
#define LED_BUILTIN 13
#define A0 14
#define A1 15
#define A2 16
#define A3 17
#define A4 18
#define A5 19
#define A6 20 // Nano: ADC6/ADC7, analog input only
#define A7 21
static const uint8_t SDA = 18, SCL = 19; // A4, A5
#define DEC 10
#define HEX 16
#define BIN 2
#define OCT 8
#define F(s) (s)
#define PI 3.1415926535897932384626433832795
#define digitalPinToInterrupt(p) ((p) == 2 ? 0 : (p) == 3 ? 1 : -1)

typedef uint8_t byte;
typedef bool boolean;

void pinMode(uint8_t pin, uint8_t mode);
void digitalWrite(uint8_t pin, uint8_t value);
int digitalRead(uint8_t pin);
int analogRead(uint8_t pin);
void analogWrite(uint8_t pin, int value);
unsigned long micros();
unsigned long millis();
void delay(unsigned long ms);
void delayMicroseconds(unsigned int us);
void attachInterrupt(uint8_t n, void (*fn)(), int mode);
// Square wave on any pin from the Timer2 compare interrupt (PWM on pins 3 and 11 stops meanwhile).
void tone(uint8_t pin, unsigned int hz, unsigned long ms = 0);
void noTone(uint8_t pin);
void detachInterrupt(uint8_t n);
inline void interrupts() { sei(); }
inline void noInterrupts() { cli(); }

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
  size_t println() { return write("\r\n"); }
  template <class T> size_t println(T v) { size_t n = print(v); return n + println(); }
  template <class T> size_t println(T v, int fmt) { size_t n = print(v, fmt); return n + println(); }
};

// USART0, also the serial monitor. Received bytes go to a 64-byte buffer from the RX interrupt.
class HardwareSerial : public Print {
 public:
  void begin(unsigned long baud);
  void end();
  int available();
  int read();
  void flush();
  explicit operator bool() const { return true; }
  using Print::write;
  size_t write(uint8_t b) override;
};
extern HardwareSerial Serial;
