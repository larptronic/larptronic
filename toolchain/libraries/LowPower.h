// Clean-room LowPower library (the API of Rocket Scream's Low-Power, MIT; no source used):
// powerDown/idle/… sleep for a watchdog period (or until an interrupt with SLEEP_FOREVER),
// drawing the board's sleep current. An interrupt ends the sleep early, as on the chip.
// shortcut: the watchdog's ±10 % period error and the ADC/BOD switches are not modelled.
#pragma once
#include <Arduino.h>
enum period_t {
  SLEEP_15MS, SLEEP_30MS, SLEEP_60MS, SLEEP_120MS, SLEEP_250MS, SLEEP_500MS,
  SLEEP_1S, SLEEP_2S, SLEEP_4S, SLEEP_8S, SLEEP_FOREVER
};
enum adc_t { ADC_OFF, ADC_ON };
enum bod_t { BOD_OFF, BOD_ON };
enum timer2_t { TIMER2_OFF, TIMER2_ON };
enum timer1_t { TIMER1_OFF, TIMER1_ON };
enum timer0_t { TIMER0_OFF, TIMER0_ON };
enum spi_t { SPI_OFF, SPI_ON };
enum usart0_t { USART0_OFF, USART0_ON };
enum twi_t { TWI_OFF, TWI_ON };

class LowPowerClass {
  static void nap(period_t p) {
    static const int16_t ms[] = {15, 30, 60, 120, 250, 500, 1000, 2000, 4000, 8000};
    __hal_sleep(1);
    __hal_wait_irq(p == SLEEP_FOREVER ? -1 : (int64_t)ms[p] * 1000);
    __hal_sleep(0);
  }

 public:
  void powerDown(period_t p, adc_t, bod_t) { nap(p); }
  void powerSave(period_t p, adc_t, bod_t, timer2_t) { nap(p); }
  void powerStandby(period_t p, adc_t, bod_t) { nap(p); }
  void powerExtStandby(period_t p, adc_t, bod_t, timer2_t) { nap(p); }
  void idle(period_t p, adc_t, timer2_t, timer1_t, timer0_t, spi_t, usart0_t, twi_t) { nap(p); }
};
inline LowPowerClass LowPower;
