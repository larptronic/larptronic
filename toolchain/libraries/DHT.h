// Clean-room DHT11 / DHT22 driver, written from the sensors' public single-wire timing: start
// pulse, response, 40 bits timed by the length of each high phase, 8-bit checksum.
// Reads at most once per 2 s (the sensor's sampling period) and otherwise returns the last values.
#pragma once
#include <Arduino.h>

#define DHT11 11
#define DHT22 22
#define AM2302 22

class DHT {
  uint8_t pin_, type_;
  float temp_ = NAN, hum_ = NAN;
  unsigned long last_ = 0;
  bool ever_ = false;

  // µs the line stays at `level` (0 on timeout).
  unsigned long hold(uint8_t level, unsigned long timeout) {
    unsigned long t0 = micros();
    while (digitalRead(pin_) == level)
      if (micros() - t0 > timeout) return 0;
    return micros() - t0 + 1;
  }

 public:
  DHT(uint8_t pin, uint8_t type) : pin_(pin), type_(type) {}
  void begin() { pinMode(pin_, INPUT_PULLUP); }

  // One transaction; false on no answer or a bad checksum.
  bool read() {
    if (ever_ && millis() - last_ < 2000) return !isnan(temp_);
    ever_ = true;
    last_ = millis();
    temp_ = hum_ = NAN;
    pinMode(pin_, OUTPUT);
    digitalWrite(pin_, LOW);
    if (type_ == DHT11) delay(20); else delayMicroseconds(1100);
    pinMode(pin_, INPUT_PULLUP);
    uint8_t b[5] = {};
    if (!hold(HIGH, 100) || !hold(LOW, 120) || !hold(HIGH, 120)) return false;
    for (int i = 0; i < 40; i++) {
      if (!hold(LOW, 100)) return false;
      unsigned long high = hold(HIGH, 120);
      if (!high) return false;
      b[i / 8] = b[i / 8] << 1 | (high > 40);
    }
    if (((b[0] + b[1] + b[2] + b[3]) & 0xFF) != b[4]) return false;
    if (type_ == DHT11) {
      hum_ = b[0] + b[1] * 0.1f;
      temp_ = b[2] + (b[3] & 0x7F) * 0.1f;
    } else {
      hum_ = (b[0] << 8 | b[1]) * 0.1f;
      temp_ = ((b[2] & 0x7F) << 8 | b[3]) * 0.1f;
      if (b[2] & 0x80) temp_ = -temp_;
    }
    return true;
  }

  // °C, or °F when `fahrenheit`; NAN when the sensor did not answer.
  float readTemperature(bool fahrenheit = false) {
    read();
    return fahrenheit ? temp_ * 1.8f + 32 : temp_;
  }
  float readHumidity() {
    read();
    return hum_;
  }
};
