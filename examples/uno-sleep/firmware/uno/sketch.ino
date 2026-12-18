// An Uno on 3×AA (5V pin, not USB) sleeps in power-down until the button on D2 (INT0) wakes
// it, then flashes the LED on D9 for 100 ms and reports how often it woke.
#include <avr/sleep.h>

volatile bool woke = false;
unsigned int wakes = 0;

void onPress() { woke = true; }

void setup() {
  pinMode(2, INPUT_PULLUP);
  pinMode(9, OUTPUT);
  Serial.begin(115200);
  attachInterrupt(digitalPinToInterrupt(2), onPress, FALLING);
}

void loop() {
  set_sleep_mode(SLEEP_MODE_PWR_DOWN);
  sleep_mode();
  if (woke) {
    woke = false;
    wakes++;
    digitalWrite(9, HIGH);
    delay(100);
    digitalWrite(9, LOW);
    Serial.print("wake ");
    Serial.println(wakes);
  }
}
