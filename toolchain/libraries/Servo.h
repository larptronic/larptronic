// Clean-room Servo for both modes, written from the public Arduino Servo reference.
// Fast mode: each servo is a host PWM pin at 50 Hz (20 ms frame).
// Accurate mode (AVR): Timer1 in normal mode at 2 MHz drives up to 8 servos one after another
// from its compare-A interrupt, like the classic library; analogWrite on pins 9/10 stops meanwhile.
// The AVR interrupt handler lives here, so include Servo.h from one source file only.
#pragma once
#include <Arduino.h>

#define MIN_PULSE_WIDTH 544
#define MAX_PULSE_WIDTH 2400
#define DEFAULT_PULSE_WIDTH 1500
#define MAX_SERVOS 8
#define SERVO_TRIM_TICKS 25 // 0.5 µs ticks

class Servo {
 public:
  struct Slot {
    uint8_t pin;
    uint16_t us; // 0 = channel free or detached
  };
  static inline Slot slots_[MAX_SERVOS];
  static inline uint8_t count_ = 0;

  uint8_t attach(int pin) { return attach(pin, MIN_PULSE_WIDTH, MAX_PULSE_WIDTH); }
  uint8_t attach(int pin, int min, int max) {
    if (ch_ == 0xff) {
      if (count_ >= MAX_SERVOS) return 0xff;
      ch_ = count_++;
    }
    min_ = min;
    max_ = max;
    pinMode(pin, OUTPUT);
    slots_[ch_].pin = pin;
    if (!us_) us_ = DEFAULT_PULSE_WIDTH;
    apply(us_);
#ifdef __AVR__
    if (!(TIMSK1 & _BV(OCIE1A))) {
      uint8_t s = SREG;
      cli();
      TCCR1A = 0;
      TCCR1B = _BV(CS11); // normal mode, /8: 0.5 µs per tick
      TCNT1 = 0;
      OCR1A = 100;
      TIFR1 = _BV(OCF1A);
      TIMSK1 |= _BV(OCIE1A);
      SREG = s;
    }
#endif
    return ch_;
  }
  void detach() {
    if (!attached()) return;
    apply(0);
    digitalWrite(slots_[ch_].pin, LOW);
  }
  void write(int v) {
    if (v < MIN_PULSE_WIDTH) v = map(constrain(v, 0, 180), 0, 180, min_, max_); // an angle
    writeMicroseconds(v);
  }
  void writeMicroseconds(int us) {
    if (ch_ == 0xff) return;
    us_ = constrain(us, min_, max_);
    if (attached()) apply(us_);
  }
  int read() { return map(readMicroseconds() + 1, min_, max_, 0, 180); }
  int readMicroseconds() { return us_; }
  bool attached() { return ch_ != 0xff && slots_[ch_].us != 0; }

 private:
  uint8_t ch_ = 0xff;
  int min_ = MIN_PULSE_WIDTH, max_ = MAX_PULSE_WIDTH;
  uint16_t us_ = 0;

  void apply(uint16_t us) {
#ifdef __AVR__
    uint8_t s = SREG;
    cli();
    slots_[ch_].us = us;
    SREG = s;
#else
    slots_[ch_].us = us;
    __hal_pwm_write(slots_[ch_].pin, us ? 20000000 : 0, us * 1000);
#endif
  }
};

#ifdef __AVR__
// Pulses one channel after another, then waits for the rest of the 20 ms frame (40000 ticks).
ISR(TIMER1_COMPA_vect) {
  static int8_t cur = -1;
  if (cur < 0) TCNT1 = 0;
  else if (Servo::slots_[cur].us) digitalWrite(Servo::slots_[cur].pin, LOW);
  if (++cur < Servo::count_) {
    // digitalWrite first: on pin 9 it clears OCR1A. The trim takes off the time from TCNT1
    // here to the pin going low in the next interrupt (entry + digitalWrite), measured.
    if (Servo::slots_[cur].us) digitalWrite(Servo::slots_[cur].pin, HIGH);
    OCR1A = TCNT1 + 2 * (Servo::slots_[cur].us ? Servo::slots_[cur].us : DEFAULT_PULSE_WIDTH) - SERVO_TRIM_TICKS;
  } else {
    OCR1A = TCNT1 + 4 < 40000u ? 40000u : TCNT1 + 4;
    cur = -1;
  }
}
#endif
