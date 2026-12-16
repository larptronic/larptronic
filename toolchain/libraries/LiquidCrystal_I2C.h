// Clean-room driver for an HD44780 character LCD behind a PCF8574 I2C backpack, with the method
// names of the common LiquidCrystal_I2C library. Written from the HD44780U and PCF8574 datasheets.
// Backpack wiring: P0 RS, P1 RW, P2 E, P3 backlight, P4–P7 D4–D7.
#pragma once
#include <Wire.h>

class LiquidCrystal_I2C : public Print {
  uint8_t addr_, cols_, rows_, bl_ = 0x08, ctrl_ = 0x04, mode_ = 0x02;
  void port(uint8_t v) { Wire.beginTransmission(addr_); Wire.write(v | bl_); Wire.endTransmission(); }
  // One byte as two nibbles; the LCD latches each on the falling edge of E.
  void send(uint8_t b, uint8_t rs) {
    uint8_t hi = (b & 0xf0) | rs, lo = (b << 4) | rs;
    Wire.beginTransmission(addr_);
    Wire.write(hi | 0x04 | bl_); Wire.write(hi | bl_);
    Wire.write(lo | 0x04 | bl_); Wire.write(lo | bl_);
    Wire.endTransmission(); // bus time exceeds the 37 µs the LCD needs per instruction
  }
  void command(uint8_t c) { send(c, 0); }

 public:
  LiquidCrystal_I2C(uint8_t addr, uint8_t cols, uint8_t rows) : addr_(addr), cols_(cols), rows_(rows) {}
  void init() { Wire.begin(); begin(cols_, rows_); }
  void begin(uint8_t cols, uint8_t rows) {
    cols_ = cols, rows_ = rows;
    delay(50);
    port(0);
    // Datasheet "initializing by instruction": three 8-bit function sets, then switch to 4 bits.
    for (uint8_t i = 0; i < 3; i++) { port(0x34); port(0x30); delayMicroseconds(4500); }
    port(0x24); port(0x20);
    command(rows > 1 ? 0x28 : 0x20);
    display();
    clear();
    command(0x04 | mode_);
  }
  void clear() { command(0x01); delayMicroseconds(2000); }
  void home() { command(0x02); delayMicroseconds(2000); }
  void setCursor(uint8_t col, uint8_t row) { command(0x80 | ((row & 1) ? 0x40 : 0) | col); }
  void display() { command(0x08 | (ctrl_ |= 0x04)); }
  void noDisplay() { command(0x08 | (ctrl_ &= ~0x04)); }
  void cursor() { command(0x08 | (ctrl_ |= 0x02)); }
  void noCursor() { command(0x08 | (ctrl_ &= ~0x02)); }
  void blink() { command(0x08 | (ctrl_ |= 0x01)); }
  void noBlink() { command(0x08 | (ctrl_ &= ~0x01)); }
  void scrollDisplayLeft() { command(0x18); }
  void scrollDisplayRight() { command(0x1c); }
  void leftToRight() { command(0x04 | (mode_ |= 0x02)); }
  void rightToLeft() { command(0x04 | (mode_ &= ~0x02)); }
  void autoscroll() { command(0x04 | (mode_ |= 0x01)); }
  void noAutoscroll() { command(0x04 | (mode_ &= ~0x01)); }
  void backlight() { bl_ = 0x08; port(0); }
  void noBacklight() { bl_ = 0; port(0); }
  // Custom glyph 0–7 from 8 rows of 5 bits.
  void createChar(uint8_t n, const uint8_t rows[8]) {
    command(0x40 | (n & 7) << 3);
    for (uint8_t i = 0; i < 8; i++) send(rows[i], 1);
  }
  using Print::write;
  size_t write(uint8_t c) override { send(c, 1); return 1; }
};
