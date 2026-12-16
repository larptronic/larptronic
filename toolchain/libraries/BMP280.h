// Clean-room BMP280 driver (I2C), written from the Bosch BMP280 datasheet: reads the trimming
// parameters, sets normal mode and applies the datasheet's integer compensation formulas.
// shortcut: oversampling ×1, no filter, no SPI; add settings when a sketch needs them.
#pragma once
#include <Wire.h>

class BMP280 {
  uint8_t addr_ = 0x76;
  uint16_t t1_ = 0, p1_ = 0;
  int16_t t2_ = 0, t3_ = 0, p_[8] = {};
  int32_t fine_ = 0;

  bool readRegs(uint8_t reg, uint8_t* out, uint8_t n) {
    Wire.beginTransmission(addr_);
    Wire.write(reg);
    if (Wire.endTransmission(false) != 0) return false;
    if (Wire.requestFrom(addr_, n) != n) return false;
    for (uint8_t i = 0; i < n; i++) out[i] = Wire.read();
    return true;
  }
  void writeReg(uint8_t reg, uint8_t v) {
    Wire.beginTransmission(addr_);
    Wire.write(reg);
    Wire.write(v);
    Wire.endTransmission();
  }
  static int32_t raw20(const uint8_t* b) { return ((int32_t)b[0] << 12) | ((int32_t)b[1] << 4) | (b[2] >> 4); }

 public:
  bool begin(uint8_t addr = 0x76) {
    addr_ = addr;
    Wire.begin();
    uint8_t id = 0, c[24];
    if (!readRegs(0xD0, &id, 1) || id != 0x58 || !readRegs(0x88, c, 24)) return false;
    t1_ = c[0] | c[1] << 8;
    t2_ = c[2] | c[3] << 8;
    t3_ = c[4] | c[5] << 8;
    p1_ = c[6] | c[7] << 8;
    for (uint8_t i = 0; i < 8; i++) p_[i] = c[8 + 2 * i] | c[9 + 2 * i] << 8;
    writeReg(0xF4, 0x27);  // temperature and pressure ×1, normal mode
    return true;
  }

  // °C.
  float readTemperature() {
    uint8_t b[3];
    if (!readRegs(0xFA, b, 3)) return NAN;
    int32_t adc = raw20(b);
    int32_t v1 = (((adc >> 3) - ((int32_t)t1_ << 1)) * t2_) >> 11;
    int32_t v2 = (((((adc >> 4) - (int32_t)t1_) * ((adc >> 4) - (int32_t)t1_)) >> 12) * t3_) >> 14;
    fine_ = v1 + v2;
    return ((fine_ * 5 + 128) >> 8) / 100.0f;
  }

  // Pa (reads the temperature first for its compensation term).
  float readPressure() {
    readTemperature();
    uint8_t b[3];
    if (!readRegs(0xF7, b, 3)) return NAN;
    int64_t v1 = (int64_t)fine_ - 128000, v2 = v1 * v1 * p_[4];
    v2 += (v1 * p_[3]) << 17;
    v2 += (int64_t)p_[2] << 35;
    v1 = ((v1 * v1 * p_[1]) >> 8) + ((v1 * p_[0]) << 12);
    v1 = ((((int64_t)1) << 47) + v1) * p1_ >> 33;
    if (v1 == 0) return 0;
    int64_t p = 1048576 - raw20(b);
    p = (((p << 31) - v2) * 3125) / v1;
    v1 = ((int64_t)p_[7] * (p >> 13) * (p >> 13)) >> 25;
    v2 = ((int64_t)p_[6] * p) >> 19;
    p = ((p + v1 + v2) >> 8) + ((int64_t)p_[5] << 4);
    return p / 256.0f;
  }
};
