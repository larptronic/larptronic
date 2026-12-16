// Clock: DS3231 time on a TM1637 display (HH:MM, blinking colon), date on Serial.
#include <RTClib.h>
#include <TM1637Display.h>

RTC_DS3231 rtc;
TM1637Display disp(2, 3);
const char* const DAYS[7] = {"Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"};

void print2(char sep, uint8_t v) {
  Serial.print(sep);
  if (v < 10) Serial.print('0');
  Serial.print(v);
}

void setup() {
  Serial.begin(9600);
  if (!rtc.begin()) Serial.println("no RTC");
  if (rtc.lostPower()) Serial.println("RTC lost power");
  Serial.print("RTC ");
  Serial.print(rtc.getTemperature());
  Serial.println(" C");
  disp.setBrightness(5);
}

void loop() {
  DateTime t = rtc.now();
  disp.showNumberDecEx(t.hour() * 100 + t.minute(), t.second() % 2 ? 0 : 0x40, true);
  Serial.print(t.year());
  print2('-', t.month());
  print2('-', t.day());
  print2(' ', t.hour());
  print2(':', t.minute());
  print2(':', t.second());
  Serial.print(' ');
  Serial.println(DAYS[t.dayOfTheWeek()]);
  delay(1000);
}
