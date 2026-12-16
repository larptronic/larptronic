// Clean-room matrix keypad scanner with the commonly used Keypad API: makeKeymap, getKey,
// waitForKey, NO_KEY. Rows are INPUT_PULLUP; each column in turn is driven low and a row read
// low means that key is down. getKey reports a key once, when it goes down.
// shortcut: one key at a time (no multi-key list or event listener); add them when needed.
#pragma once
#include <Arduino.h>

#define NO_KEY '\0'
#define makeKeymap(x) ((char*)(x))

class Keypad {
  const char* map_;
  const uint8_t *rows_, *cols_;
  uint8_t nrows_, ncols_;
  bool ready_ = false;
  char held_ = NO_KEY;
  unsigned long last_ = 0;

  char scan() {
    if (!ready_) {  // pins are set up at the first scan: a global object is built before the HAL is up
      for (uint8_t r = 0; r < nrows_; r++) pinMode(rows_[r], INPUT_PULLUP);
      ready_ = true;
    }
    char found = NO_KEY;
    for (uint8_t c = 0; c < ncols_; c++) {
      pinMode(cols_[c], OUTPUT);
      digitalWrite(cols_[c], LOW);
      for (uint8_t r = 0; r < nrows_; r++)
        if (found == NO_KEY && digitalRead(rows_[r]) == LOW) found = map_[r * ncols_ + c];
      pinMode(cols_[c], INPUT);
    }
    return found;
  }

 public:
  unsigned debounceTime = 10;  // ms between scans

  Keypad(char* keymap, const uint8_t* rowPins, const uint8_t* colPins, uint8_t rows, uint8_t cols)
      : map_(keymap), rows_(rowPins), cols_(colPins), nrows_(rows), ncols_(cols) {}

  void setDebounceTime(unsigned ms) { debounceTime = ms; }

  char getKey() {
    if (ready_ && millis() - last_ < debounceTime) return NO_KEY;
    last_ = millis();
    char k = scan(), was = held_;
    held_ = k;
    return k != was ? k : NO_KEY;
  }

  char waitForKey() {
    char k;
    while ((k = getKey()) == NO_KEY) delay(1);
    return k;
  }
};
