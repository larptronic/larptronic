// Clean-room Wire (I2C master) for both modes, written from the public Arduino Wire reference.
// Fast mode: each bus step is one host call and the bus time is charged as SCL clocks.
// Accurate mode (AVR): polls the TWI peripheral as the ATmega328P datasheet describes.
// shortcut: master only (no onReceive/onRequest), no timeouts; add them when a sketch needs slave mode.
#pragma once
#include <Arduino.h>
#ifdef __AVR__
#include <util/twi.h>
#endif

class TwoWire : public Print {
  uint8_t addr_ = 0, tx_[32], txn_ = 0, rx_[32], rxn_ = 0, rxi_ = 0;
  bool tx_on_ = false;
#ifdef __AVR__
  static uint8_t step(uint8_t cr) {
    TWCR = cr | _BV(TWINT) | _BV(TWEN);
    while (!(TWCR & _BV(TWINT))) {}
    return TW_STATUS;
  }
  static bool start(uint8_t a, bool read) {
    uint8_t s = step(_BV(TWSTA));
    if (s != TW_START && s != TW_REP_START) return false;
    TWDR = a << 1 | read;
    s = step(0);
    return s == TW_MT_SLA_ACK || s == TW_MR_SLA_ACK;
  }
  static bool send(uint8_t b) { TWDR = b; return step(0) == TW_MT_DATA_ACK; }
  static uint8_t recv(bool ack) { step(ack ? _BV(TWEA) : 0); return TWDR; }
  static void stop() {
    TWCR = _BV(TWINT) | _BV(TWEN) | _BV(TWSTO);
    while (TWCR & _BV(TWSTO)) {}
  }

 public:
  void begin() { TWSR = 0; setClock(100000); TWCR = _BV(TWEN); }
  void end() { TWCR = 0; }
  void setClock(uint32_t hz) { TWBR = (F_CPU / hz - 16) / 2; }
#else
  uint32_t hz_ = 100000;
  uint64_t ns_ = 0;
  // Start/address is 10 SCL clocks, every other byte 9.
  void bus(uint32_t clocks) {
    ns_ += (uint64_t)clocks * 1000000000u / hz_;
    if (ns_ >= 1000) __hal_delay_us((int64_t)(ns_ / 1000));
    ns_ %= 1000;
  }
  bool start(uint8_t a, bool read) { bus(10); return __hal_i2c_start(SDA, SCL, a, read); }
  bool send(uint8_t b) { bus(9); return __hal_i2c_write(b); }
  uint8_t recv(bool ack) { bus(9); return (uint8_t)__hal_i2c_read(ack); }
  static void stop() { __hal_i2c_stop(); }

 public:
  void begin() { hz_ = 100000; }
  void end() {}
  void setClock(uint32_t hz) { if (hz) hz_ = hz; }
#endif
  void beginTransmission(int addr) { addr_ = addr; txn_ = 0; tx_on_ = true; }
  using Print::write;
  size_t write(uint8_t b) override {
    if (!tx_on_ || txn_ == sizeof tx_) return 0;
    tx_[txn_++] = b;
    return 1;
  }
  // 0 ok, 2 address not acknowledged, 3 data not acknowledged. A NACK always ends with STOP.
  uint8_t endTransmission(bool sendStop = true) {
    tx_on_ = false;
    uint8_t err = start(addr_, false) ? 0 : 2;
    for (uint8_t i = 0; !err && i < txn_; i++) err = send(tx_[i]) ? 0 : 3;
    if (sendStop || err) stop();
    return err;
  }
  uint8_t requestFrom(int addr, int n, int sendStop = true) {
    if (n > (int)sizeof rx_) n = sizeof rx_;
    rxi_ = rxn_ = 0;
    bool ok = start(addr, true);
    while (ok && rxn_ < n) { rx_[rxn_] = recv(rxn_ + 1 < n); rxn_++; }
    if (sendStop || !ok) stop();
    return rxn_;
  }
  int available() { return rxn_ - rxi_; }
  int read() { return rxi_ < rxn_ ? rx_[rxi_++] : -1; }
  int peek() { return rxi_ < rxn_ ? rx_[rxi_] : -1; }
  void flush() {}
};
inline TwoWire Wire;
