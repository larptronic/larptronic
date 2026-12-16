// Clean-room Stepper library with the public Arduino Stepper API (4-wire, full steps).
// For a 28BYJ-48 on a ULN2003 board, pass the pins as IN1, IN3, IN2, IN4.
// shortcut: 4-wire only (no 2- or 5-wire variants); add them when a sketch needs one.
#pragma once
#include <Arduino.h>

class Stepper {
  int steps_, pins_[4], index_ = 0;
  unsigned long delay_us_ = 0;
  bool ready_ = false;

  void coils(int i) {
    static const uint8_t seq[4] = {0b1010, 0b0110, 0b0101, 0b1001};  // pin1..pin4 = bits 3..0
    for (int k = 0; k < 4; k++) digitalWrite(pins_[k], (seq[i] >> (3 - k)) & 1);
  }

 public:
  // Pins become outputs at the first step: a global object is built before the HAL is up.
  Stepper(int steps, int p1, int p2, int p3, int p4) : steps_(steps), pins_{p1, p2, p3, p4} {}
  void setSpeed(long rpm) { delay_us_ = rpm > 0 ? 60UL * 1000000UL / steps_ / rpm : 0; }
  // Blocks for |n| steps; positive n steps forward.
  void step(int n) {
    if (!ready_) {
      for (int p : pins_) pinMode(p, OUTPUT);
      ready_ = true;
    }
    int dir = n > 0 ? 1 : -1;
    for (int left = n > 0 ? n : -n; left > 0; left--) {
      index_ = (index_ + dir + steps_) % steps_;
      coils(index_ % 4);
      delayMicroseconds(delay_us_);
    }
  }
};
