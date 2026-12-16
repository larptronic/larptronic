// Clean-room DS3231 real-time clock driver (I2C, address 0x68) with the commonly used RTClib
// API: RTC_DS3231::begin/now/adjust/lostPower/getTemperature and a DateTime value type.
// shortcut: DS3231 only (no DS1307/PCF8523), no alarms or square wave; add them when needed.
#pragma once
#include <Wire.h>

class DateTime {
  uint16_t y_ = 2000;
  uint8_t m_ = 1, d_ = 1, hh_ = 0, mm_ = 0, ss_ = 0;

  static long days(long y, long m, long d) {  // days since 1970-01-01, proleptic Gregorian
    y -= m <= 2;
    long era = (y >= 0 ? y : y - 399) / 400, yoe = y - era * 400;
    long doy = (153 * (m + (m > 2 ? -3 : 9)) + 2) / 5 + d - 1;
    return era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
  }
  static uint8_t two(const char* p) { return (p[0] >= '0' ? p[0] - '0' : 0) * 10 + (p[1] - '0'); }

 public:
  DateTime(uint16_t y, uint8_t m, uint8_t d, uint8_t hh = 0, uint8_t mm = 0, uint8_t ss = 0)
      : y_(y), m_(m), d_(d), hh_(hh), mm_(mm), ss_(ss) {}
  DateTime(uint32_t t = 946684800UL) {
    long z = t / 86400 + 719468;
    uint32_t s = t % 86400;
    long era = z / 146097, doe = z - era * 146097;
    long yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    long doy = doe - (365 * yoe + yoe / 4 - yoe / 100), mp = (5 * doy + 2) / 153;
    d_ = doy - (153 * mp + 2) / 5 + 1;
    m_ = mp < 10 ? mp + 3 : mp - 9;
    y_ = yoe + era * 400 + (m_ <= 2);
    hh_ = s / 3600;
    mm_ = s / 60 % 60;
    ss_ = s % 60;
  }
  // From the compiler's __DATE__ ("Dec 16 2026") and __TIME__ ("12:34:56").
  DateTime(const char* date, const char* time) {
    static const char names[] = "JanFebMarAprMayJunJulAugSepOctNovDec";
    for (uint8_t i = 0; i < 12; i++)
      if (names[3 * i] == date[0] && names[3 * i + 1] == date[1] && names[3 * i + 2] == date[2]) m_ = i + 1;
    d_ = two(date + 4);
    y_ = 2000 + two(date + 9);
    hh_ = two(time);
    mm_ = two(time + 3);
    ss_ = two(time + 6);
  }
  uint16_t year() const { return y_; }
  uint8_t month() const { return m_; }
  uint8_t day() const { return d_; }
  uint8_t hour() const { return hh_; }
  uint8_t minute() const { return mm_; }
  uint8_t second() const { return ss_; }
  uint8_t dayOfTheWeek() const { return (days(y_, m_, d_) + 4) % 7; }  // 0 = Sunday
  uint32_t unixtime() const { return days(y_, m_, d_) * 86400UL + hh_ * 3600UL + mm_ * 60UL + ss_; }
};

class RTC_DS3231 {
  static uint8_t bcd(uint8_t v) { return (v / 10) << 4 | v % 10; }
  static uint8_t bin(uint8_t b) { return (b >> 4) * 10 + (b & 15); }
  static uint8_t read(uint8_t reg) {
    Wire.beginTransmission(0x68);
    Wire.write(reg);
    Wire.endTransmission(false);
    Wire.requestFrom((uint8_t)0x68, (uint8_t)1);
    return Wire.read();
  }

 public:
  bool begin() {
    Wire.begin();
    Wire.beginTransmission(0x68);
    return Wire.endTransmission() == 0;
  }
  // The oscillator stopped since the time was last set (or it never was).
  bool lostPower() { return read(0x0F) >> 7; }
  void adjust(const DateTime& t) {
    Wire.beginTransmission(0x68);
    Wire.write((uint8_t)0);
    Wire.write(bcd(t.second()));
    Wire.write(bcd(t.minute()));
    Wire.write(bcd(t.hour()));
    Wire.write(bcd(t.dayOfTheWeek() + 1));
    Wire.write(bcd(t.day()));
    Wire.write(bcd(t.month()));
    Wire.write(bcd(t.year() % 100));
    Wire.endTransmission();
    uint8_t status = read(0x0F);
    Wire.beginTransmission(0x68);
    Wire.write((uint8_t)0x0F);
    Wire.write((uint8_t)(status & 0x7F));
    Wire.endTransmission();
  }
  DateTime now() {
    Wire.beginTransmission(0x68);
    Wire.write((uint8_t)0);
    Wire.endTransmission(false);
    Wire.requestFrom((uint8_t)0x68, (uint8_t)7);
    uint8_t r[7];
    for (uint8_t i = 0; i < 7; i++) r[i] = Wire.read();
    return DateTime(2000 + bin(r[6]), bin(r[5] & 0x1F), bin(r[4]), bin(r[2] & 0x3F), bin(r[1]), bin(r[0] & 0x7F));
  }
  float getTemperature() {
    Wire.beginTransmission(0x68);
    Wire.write((uint8_t)0x11);
    Wire.endTransmission(false);
    Wire.requestFrom((uint8_t)0x68, (uint8_t)2);
    int8_t msb = Wire.read();
    uint8_t lsb = Wire.read();
    return msb + (lsb >> 6) * 0.25f;
  }
};
