// Runtime pieces of the fast-mode HAL that are not header-inline.
#include <Arduino.h>

HardwareSerial Serial(0);
HardwareSerial Serial1(1), Serial2(2), Serial3(3); // Mega only; declared by its variant

extern "C" {
// The host calls interrupt handlers through this (they are function-table indices).
__attribute__((export_name("lt_isr"))) void lt_isr(void (*fn)()) { fn(); }
// FreeRTOS tasks start here (the board switches shadow stacks; returning ends the task).
__attribute__((export_name("lt_task"))) void lt_task(void (*fn)(void*), void* arg) { fn(arg); }
void* memcpy(void* d, const void* s, size_t n) {
  auto* dp = (unsigned char*)d; auto* sp = (const unsigned char*)s;
  while (n--) *dp++ = *sp++;
  return d;
}
void* memmove(void* d, const void* s, size_t n) {
  auto* dp = (unsigned char*)d; auto* sp = (const unsigned char*)s;
  if (dp < sp) { while (n--) *dp++ = *sp++; } else { dp += n; sp += n; while (n--) *--dp = *--sp; }
  return d;
}
void* memset(void* d, int c, size_t n) {
  auto* dp = (unsigned char*)d;
  while (n--) *dp++ = (unsigned char)c;
  return d;
}
int memcmp(const void* a, const void* b, size_t n) {
  auto* x = (const unsigned char*)a; auto* y = (const unsigned char*)b;
  for (; n; --n, ++x, ++y) if (*x != *y) return *x - *y;
  return 0;
}
size_t strlen(const char* s) { size_t n = 0; while (s[n]) ++n; return n; }
}

size_t Print::print(unsigned long v, int base) {
  char buf[33]; int i = 32; buf[i] = 0;
  if (base < 2) base = 10;
  do { int d = v % base; buf[--i] = d < 10 ? '0' + d : 'A' + d - 10; v /= base; } while (v);
  return write(buf + i);
}

size_t Print::print(long v, int base) {
  if (base == 10 && v < 0) return print('-') + print((unsigned long)(-v), 10);
  return print((unsigned long)v, base);
}

size_t Print::print(double v, int digits) {
  size_t n = 0;
  if (v < 0) { n += print('-'); v = -v; }
  double r = 0.5;
  for (int i = 0; i < digits; ++i) r /= 10;
  v += r;
  unsigned long ip = (unsigned long)v;
  n += print(ip);
  if (digits > 0) n += print('.');
  double rem = v - (double)ip;
  while (digits-- > 0) { rem *= 10; int d = (int)rem; n += print((char)('0' + d)); rem -= d; }
  return n;
}

// Deterministic LCG; same sequence on every run and target.
static unsigned long rng_state = 1;
void randomSeed(unsigned long seed) { if (seed) rng_state = seed; }
long random(long max) {
  rng_state = rng_state * 1103515245u + 12345u;
  return max > 0 ? (long)((rng_state >> 1) % (unsigned long)max) : 0;
}
long random(long min, long max) { return min >= max ? min : min + random(max - min); }
