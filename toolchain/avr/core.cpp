// Clean-room Arduino core for the ATmega328P at 16 MHz (see Arduino.h). Timer use follows the
// Uno: timer0 fast PWM /64 (overflow = clock), timers 1 and 2 phase-correct 8-bit PWM /64.
#include "Arduino.h"
#include <avr/sleep.h>

HardwareSerial Serial;

// Uno pins: D0–D7 port D, D8–D13 port B, A0–A5 (14–19) port C. Each port is PINx, DDRx, PORTx.
static volatile uint8_t* port(uint8_t pin) { return &PINB + 3 * (pin < 8 ? 2 : pin < 14 ? 0 : 1); }
static uint8_t mask(uint8_t pin) { return 1 << (pin < 8 ? pin : pin < 14 ? pin - 8 : pin - 14); }

// Connects (on) or disconnects a pin's timer output; returns false for pins without PWM.
static bool pwm(uint8_t pin, bool on, uint8_t duty) {
  volatile uint8_t* tccr;
  uint8_t com;
  switch (pin) {
    case 3: tccr = &TCCR2A; com = _BV(COM2B1); OCR2B = duty; break;
    case 5: tccr = &TCCR0A; com = _BV(COM0B1); OCR0B = duty; break;
    case 6: tccr = &TCCR0A; com = _BV(COM0A1); OCR0A = duty; break;
    case 9: tccr = &TCCR1A; com = _BV(COM1A1); OCR1A = duty; break;
    case 10: tccr = &TCCR1A; com = _BV(COM1B1); OCR1B = duty; break;
    case 11: tccr = &TCCR2A; com = _BV(COM2A1); OCR2A = duty; break;
    default: return false;
  }
  if (on) *tccr |= com;
  else *tccr &= ~com;
  return true;
}

void pinMode(uint8_t pin, uint8_t mode) {
  if (pin > 19) return;
  volatile uint8_t* p = port(pin);
  uint8_t m = mask(pin), s = SREG;
  cli();
  if (mode == OUTPUT) {
    p[1] |= m;
  } else {
    p[1] &= ~m;
    if (mode == INPUT_PULLUP) p[2] |= m;
    else p[2] &= ~m;
  }
  SREG = s;
}

void digitalWrite(uint8_t pin, uint8_t value) {
  if (pin > 19) return;
  volatile uint8_t* p = port(pin);
  uint8_t m = mask(pin), s = SREG;
  cli();
  pwm(pin, false, 0);
  if (value) p[2] |= m;
  else p[2] &= ~m;
  SREG = s;
}

int digitalRead(uint8_t pin) { return pin <= 19 && (port(pin)[0] & mask(pin)) ? HIGH : LOW; }

void analogWrite(uint8_t pin, int value) {
  pinMode(pin, OUTPUT);
  if (value <= 0 || value >= 255 || !pwm(pin, true, value)) digitalWrite(pin, value >= 128);
}

int analogRead(uint8_t pin) {
  if (pin >= 14) pin -= 14;
  ADMUX = _BV(REFS0) | (pin & 7);
  ADCSRA |= _BV(ADSC);
  while (ADCSRA & _BV(ADSC)) {
  }
  uint8_t lo = ADCL;
  return (ADCH << 8) | lo;
}

// Timer0 overflows every 64 × 256 cycles = 1024 µs.
static volatile unsigned long ovf, ms;
static volatile uint16_t ms_frac;
ISR(TIMER0_OVF_vect) {
  ovf++;
  ms++;
  ms_frac += 24;
  if (ms_frac >= 1000) {
    ms_frac -= 1000;
    ms++;
  }
}

unsigned long millis() {
  uint8_t s = SREG;
  cli();
  unsigned long t = ms;
  SREG = s;
  return t;
}

unsigned long micros() {
  uint8_t s = SREG;
  cli();
  unsigned long o = ovf;
  uint8_t t = TCNT0;
  if ((TIFR0 & _BV(TOV0)) && t < 255) o++; // overflow not yet serviced
  SREG = s;
  return ((o << 8) + t) * 4;
}

void delay(unsigned long n) {
  unsigned long start = micros();
  while (n) {
    if (micros() - start >= 1000) {
      n--;
      start += 1000;
    } else if (n > 2 && (SREG & _BV(SREG_I))) {
      // The next interrupt (timer0, ≤ 1.024 ms away) cannot overshoot: same timing as busy
      // waiting, far fewer instructions to simulate.
      set_sleep_mode(SLEEP_MODE_IDLE);
      sleep_mode();
    }
  }
}

void delayMicroseconds(unsigned int us) {
  if (us <= 1) return;
  us = (us << 2) - 4; // 4 iterations of 4 cycles per µs, minus the call overhead
  asm volatile("1: sbiw %0, 1\n\tbrne 1b" : "=w"(us) : "0"(us));
}

static void (*volatile handlers[2])();
void attachInterrupt(uint8_t n, void (*fn)(), int mode) {
  if (n > 1) return;
  handlers[n] = fn;
  EICRA = (EICRA & ~(3 << (2 * n))) | ((mode & 3) << (2 * n)); // ISCn1:0 = LOW, CHANGE, FALLING, RISING
  EIFR = _BV(n);
  EIMSK |= _BV(n);
}
void detachInterrupt(uint8_t n) {
  if (n > 1) return;
  EIMSK &= ~_BV(n);
  handlers[n] = 0;
}
ISR(INT0_vect) {
  if (handlers[0]) handlers[0]();
}
ISR(INT1_vect) {
  if (handlers[1]) handlers[1]();
}

static volatile uint8_t rx[64], rx_head, rx_tail;
ISR(USART_RX_vect) {
  uint8_t c = UDR0, next = (rx_head + 1) & 63;
  if (next != rx_tail) {
    rx[rx_head] = c;
    rx_head = next;
  }
}

void HardwareSerial::begin(unsigned long baud) {
  uint16_t ubrr = (F_CPU / 4 / baud - 1) / 2; // double speed, rounded
  UCSR0A = _BV(U2X0);
  UBRR0H = ubrr >> 8;
  UBRR0L = ubrr;
  UCSR0C = _BV(UCSZ01) | _BV(UCSZ00); // 8N1
  UCSR0B = _BV(RXEN0) | _BV(TXEN0) | _BV(RXCIE0);
}
void HardwareSerial::end() { UCSR0B = 0; }
int HardwareSerial::available() { return (uint8_t)(rx_head - rx_tail) & 63; }
int HardwareSerial::read() {
  if (rx_head == rx_tail) return -1;
  uint8_t c = rx[rx_tail];
  rx_tail = (rx_tail + 1) & 63;
  return c;
}
// Writes go to a 64-byte buffer emptied by the UDRE interrupt, so print() returns at once.
static volatile uint8_t tx[64], tx_head, tx_tail;
static void tx_next() {
  UDR0 = tx[tx_tail];
  tx_tail = (tx_tail + 1) & 63;
  if (tx_head == tx_tail) UCSR0B &= ~_BV(UDRIE0);
}
ISR(USART_UDRE_vect) { tx_next(); }
// Waits for buffer space; with interrupts off (inside an ISR) it sends bytes itself.
static void tx_wait(uint8_t until_tail) {
  while (tx_tail != until_tail) {
    if (!(SREG & _BV(SREG_I)) && (UCSR0A & _BV(UDRE0)) && tx_head != tx_tail) tx_next();
  }
}
void HardwareSerial::flush() { tx_wait(tx_head); }
size_t HardwareSerial::write(uint8_t b) {
  uint8_t next = (tx_head + 1) & 63;
  while (next == tx_tail) tx_wait((tx_tail + 1) & 63);
  uint8_t s = SREG;
  cli();
  tx[tx_head] = b;
  tx_head = next;
  UCSR0B |= _BV(UDRIE0);
  SREG = s;
  return 1;
}

size_t Print::print(unsigned long v, int base) {
  char buf[33];
  int i = 32;
  buf[i] = 0;
  if (base < 2) base = 10;
  do {
    int d = v % base;
    buf[--i] = d < 10 ? '0' + d : 'A' + d - 10;
    v /= base;
  } while (v);
  return write(buf + i);
}

size_t Print::print(long v, int base) {
  if (base == 10 && v < 0) return print('-') + print((unsigned long)(-v), 10);
  return print((unsigned long)v, base);
}

size_t Print::print(double v, int digits) {
  size_t n = 0;
  if (v < 0) {
    n += print('-');
    v = -v;
  }
  double r = 0.5;
  for (int i = 0; i < digits; ++i) r /= 10;
  v += r;
  unsigned long ip = (unsigned long)v;
  n += print(ip);
  if (digits > 0) n += print('.');
  double rem = v - (double)ip;
  while (digits-- > 0) {
    rem *= 10;
    int d = (int)rem;
    n += print((char)('0' + d));
    rem -= d;
  }
  return n;
}

static volatile uint8_t tone_pin = 0xff;
static volatile long tone_toggles; // left until a timed tone stops; < 0 = until noTone()

void tone(uint8_t pin, unsigned int hz, unsigned long ms) {
  if (tone_pin != 0xff && tone_pin != pin) return;
  if (hz == 0) {
    tone_pin = pin;
    noTone(pin);
    return;
  }
  static const uint16_t div[] = {1, 8, 32, 64, 128, 256, 1024};
  uint8_t cs = 0;
  unsigned long top;
  // CTC: the compare match toggles the pin, at F_CPU / (2 · prescaler · (OCR2A + 1)).
  while ((top = F_CPU / 2 / div[cs] / hz) > 256 && cs < 6) cs++;
  if (top > 256) top = 256;
  if (top < 1) top = 1;
  pinMode(pin, OUTPUT);
  uint8_t s = SREG;
  cli();
  pwm(pin, false, 0);
  tone_pin = pin;
  tone_toggles = ms ? (long)(2UL * hz * ms / 1000) : -1;
  TCCR2A = _BV(WGM21);
  TCCR2B = cs + 1;
  OCR2A = top - 1;
  TCNT2 = 0;
  TIMSK2 = _BV(OCIE2A);
  SREG = s;
}

void noTone(uint8_t pin) {
  if (pin != tone_pin) return;
  uint8_t s = SREG;
  cli();
  TIMSK2 = 0;
  TCCR2A = _BV(WGM20); // back to the PWM setup of main()
  TCCR2B = _BV(CS22);
  tone_pin = 0xff;
  port(pin)[2] &= ~mask(pin);
  SREG = s;
}

ISR(TIMER2_COMPA_vect) {
  if (tone_toggles == 0) {
    noTone(tone_pin);
    return;
  }
  if (tone_toggles > 0) tone_toggles--;
  port(tone_pin)[2] ^= mask(tone_pin);
}

// Same LCG as fast mode: same sequence in both modes.
static unsigned long rng_state = 1;
void randomSeed(unsigned long seed) {
  if (seed) rng_state = seed;
}
long random(long max) {
  rng_state = rng_state * 1103515245u + 12345u;
  return max > 0 ? (long)((rng_state >> 1) % (unsigned long)max) : 0;
}
long random(long min, long max) { return min >= max ? min : min + random(max - min); }

int main() {
  TCCR0A = _BV(WGM01) | _BV(WGM00);
  TCCR0B = _BV(CS01) | _BV(CS00);
  TIMSK0 = _BV(TOIE0);
  TCCR1A = _BV(WGM10);
  TCCR1B = _BV(CS11) | _BV(CS10);
  TCCR2A = _BV(WGM20);
  TCCR2B = _BV(CS22);
  ADCSRA = _BV(ADEN) | _BV(ADPS2) | _BV(ADPS1) | _BV(ADPS0);
  sei();
  setup();
  for (;;) loop();
}
