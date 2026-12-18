// Clean-room <avr/sleep.h> for fast mode, after the avr-libc interface: sleep_cpu() sleeps until
// the next interrupt, drawing the board's sleep current. Accurate mode uses avr-libc's own.
// shortcut: every mode sleeps alike (one sleep current per board); set the current per mode
// when IDLE vs POWER_DOWN budgets matter.
#pragma once
#define SLEEP_MODE_IDLE 0
#define SLEEP_MODE_ADC 1
#define SLEEP_MODE_PWR_DOWN 2
#define SLEEP_MODE_PWR_SAVE 3
#define SLEEP_MODE_STANDBY 6
#define SLEEP_MODE_EXT_STANDBY 7
inline bool __sleep_enabled = false;
inline void set_sleep_mode(int) {}
inline void sleep_enable() { __sleep_enabled = true; }
inline void sleep_disable() { __sleep_enabled = false; }
inline void sleep_cpu() {
  if (!__sleep_enabled) return; // SE clear: SLEEP is a no-op
  __hal_sleep(1);
  __hal_wait_irq(-1);
  __hal_sleep(0);
}
inline void sleep_mode() { sleep_enable(); sleep_cpu(); sleep_disable(); }
inline void sleep_bod_disable() {}
