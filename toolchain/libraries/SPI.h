// Clean-room SPI (controller) for both modes, written from the public Arduino SPI reference.
// Fast mode: one host call per byte on the board's SPI pins. Accurate mode (AVR): the
// ATmega328P SPI peripheral, polled as its datasheet describes.
// shortcut: the simulated devices take mode 0 only; data mode and clock are stored, not
// modelled, and fast mode charges no bus time.
#pragma once
#include <Arduino.h>

#ifndef MSBFIRST
#define LSBFIRST 0
#define MSBFIRST 1
#endif
#define SPI_MODE0 0x00
#define SPI_MODE1 0x04
#define SPI_MODE2 0x08
#define SPI_MODE3 0x0C
#define SPI_CLOCK_DIV4 0x00
#define SPI_CLOCK_DIV16 0x01
#define SPI_CLOCK_DIV64 0x02
#define SPI_CLOCK_DIV128 0x03
#define SPI_CLOCK_DIV2 0x04
#define SPI_CLOCK_DIV8 0x05
#define SPI_CLOCK_DIV32 0x06

#ifdef ARDUINO_AVR_MEGA2560
static const uint8_t SS = 53, MOSI = 51, MISO = 50, SCK = 52;
#else
static const uint8_t SS = 10, MOSI = 11, MISO = 12, SCK = 13;
#endif

#ifndef __AVR__
extern "C" __attribute__((import_module("hal"), import_name("spi_transfer"))) int32_t
__hal_spi_transfer(int32_t sck, int32_t mosi, int32_t miso, int32_t byte);
#endif

class SPISettings {
 public:
  SPISettings(uint32_t clock = 4000000, uint8_t order = MSBFIRST, uint8_t mode = SPI_MODE0)
      : clock(clock), order(order), mode(mode) {}
  uint32_t clock;
  uint8_t order, mode;
};

class SPIClass {
  uint8_t order_ = MSBFIRST;

 public:
  void begin() {
    // SS as an output keeps the AVR in controller mode; SCK and MOSI are driven by SPI.
    pinMode(SS, OUTPUT);
    digitalWrite(SS, HIGH);
    pinMode(SCK, OUTPUT);
    pinMode(MOSI, OUTPUT);
#ifdef __AVR__
    SPCR = _BV(SPE) | _BV(MSTR); // f/4 = 4 MHz, mode 0, MSB first
#endif
  }
  void end() {
#ifdef __AVR__
    SPCR &= ~_BV(SPE);
#endif
  }
  void beginTransaction(SPISettings s) {
    setBitOrder(s.order);
    setDataMode(s.mode);
#ifdef __AVR__
    // Smallest divider whose clock is at most s.clock: f/2, f/4, …, f/128.
    uint8_t d = 0;
    while (d < 6 && F_CPU / (2UL << d) > s.clock) d++;
    static const uint8_t bits[] = {0x04, 0x00, 0x05, 0x01, 0x06, 0x02, 0x03};
    setClockDivider(bits[d]);
#endif
  }
  void endTransaction() {}
  void setBitOrder(uint8_t order) {
    order_ = order;
#ifdef __AVR__
    if (order == LSBFIRST) SPCR |= _BV(DORD);
    else SPCR &= ~_BV(DORD);
#endif
  }
  void setDataMode(uint8_t mode) {
#ifdef __AVR__
    SPCR = (SPCR & ~0x0C) | (mode & 0x0C);
#else
    (void)mode;
#endif
  }
  void setClockDivider(uint8_t div) {
#ifdef __AVR__
    SPCR = (SPCR & ~0x03) | (div & 0x03);
    SPSR = (SPSR & ~1) | ((div >> 2) & 1);
#else
    (void)div;
#endif
  }
  uint8_t transfer(uint8_t b) {
#ifdef __AVR__
    SPDR = b;
    while (!(SPSR & _BV(SPIF))) {}
    return SPDR;
#else
    if (order_ == MSBFIRST) return (uint8_t)__hal_spi_transfer(SCK, MOSI, MISO, b);
    return rev(__hal_spi_transfer(SCK, MOSI, MISO, rev(b)));
#endif
  }
  uint16_t transfer16(uint16_t w) {
    if (order_ == LSBFIRST) return transfer(w) | transfer(w >> 8) << 8;
    uint16_t hi = transfer(w >> 8);
    return hi << 8 | transfer(w);
  }
  void transfer(void* buf, size_t n) {
    for (uint8_t* p = (uint8_t*)buf; n--; p++) *p = transfer(*p);
  }

 private:
  static uint8_t rev(int32_t v) {
    uint8_t b = v, r = 0;
    for (uint8_t i = 0; i < 8; i++, b >>= 1) r = r << 1 | (b & 1);
    return r;
  }
};

inline SPIClass SPI;
