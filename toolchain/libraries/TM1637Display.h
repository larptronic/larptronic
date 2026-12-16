// Clean-room driver for TM1637 4-digit LED modules, with the commonly used TM1637Display API.
// Open-drain bus as on the chip: a 1 releases the line (INPUT_PULLUP), a 0 drives it low, so the
// chip's ACK never fights the sketch. Segment bit 0 = a .. bit 6 = g, bit 7 = dot/colon.
#pragma once
#include <Arduino.h>

#define SEG_A 0b00000001
#define SEG_B 0b00000010
#define SEG_C 0b00000100
#define SEG_D 0b00001000
#define SEG_E 0b00010000
#define SEG_F 0b00100000
#define SEG_G 0b01000000
#define SEG_DP 0b10000000

class TM1637Display {
  uint8_t clk_, dio_;
  unsigned bit_us_;
  uint8_t control_ = 0x88 | 7;  // on, full brightness
  bool ready_ = false;

  void line(uint8_t pin, bool high) {
    if (high) {
      pinMode(pin, INPUT_PULLUP);
    } else {
      pinMode(pin, OUTPUT);
      digitalWrite(pin, LOW);
    }
    delayMicroseconds(bit_us_);
  }
  void start() {
    if (!ready_) {  // pins are set up at the first write: a global object is built before the HAL is up
      line(clk_, true);
      line(dio_, true);
      ready_ = true;
    }
    line(dio_, false);
  }
  void stop() {
    line(clk_, false);
    line(dio_, false);
    line(clk_, true);
    line(dio_, true);
  }
  bool write(uint8_t b) {
    for (int i = 0; i < 8; i++) {
      line(clk_, false);
      line(dio_, (b >> i) & 1);
      line(clk_, true);
    }
    line(clk_, false);
    line(dio_, true);
    line(clk_, true);
    bool ack = digitalRead(dio_) == LOW;
    line(clk_, false);
    return ack;
  }

 public:
  TM1637Display(uint8_t clk, uint8_t dio, unsigned bitDelay = 50) : clk_(clk), dio_(dio), bit_us_(bitDelay) {}

  // Applied at the next setSegments / showNumber call, as on the original API.
  void setBrightness(uint8_t brightness, bool on = true) { control_ = (on ? 0x88 : 0x80) | (brightness & 7); }

  void setSegments(const uint8_t segments[], uint8_t length = 4, uint8_t pos = 0) {
    start();
    write(0x40);  // data, auto-increment
    stop();
    start();
    write(0xC0 | (pos & 3));
    for (uint8_t i = 0; i < length; i++) write(segments[i]);
    stop();
    start();
    write(control_);
    stop();
  }

  void clear() {
    const uint8_t blank[4] = {0, 0, 0, 0};
    setSegments(blank);
  }

  static uint8_t encodeDigit(uint8_t digit) {
    static const uint8_t font[16] = {0x3F, 0x06, 0x5B, 0x4F, 0x66, 0x6D, 0x7D, 0x07,
                                     0x7F, 0x6F, 0x77, 0x7C, 0x39, 0x5E, 0x79, 0x71};
    return font[digit & 15];
  }

  // dots: bit 7 = after digit 0, bit 6 = after digit 1 (the colon on clock modules), ...
  void showNumberDecEx(int num, uint8_t dots = 0, bool leading_zero = false, uint8_t length = 4, uint8_t pos = 0) {
    uint8_t digits[4] = {0, 0, 0, 0};
    bool negative = num < 0;
    long n = negative ? -(long)num : num;
    for (int i = length - 1; i >= 0; i--) {
      bool blank = n == 0 && !leading_zero && i != length - 1;
      digits[i] = blank ? 0 : encodeDigit(n % 10);
      if (n == 0 && !leading_zero && i != length - 1 && negative) {
        digits[i] = SEG_G;
        negative = false;
      }
      n /= 10;
    }
    for (int i = 0; i < length; i++)
      if ((dots << i) & 0x80) digits[i] |= SEG_DP;
    setSegments(digits, length, pos);
  }

  void showNumberDec(int num, bool leading_zero = false, uint8_t length = 4, uint8_t pos = 0) {
    showNumberDecEx(num, 0, leading_zero, length, pos);
  }
};
