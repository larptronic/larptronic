// Code lock: type 1 7 D then # (keys print on Serial); a right code beeps the active buzzer
// (through an NPN: it draws ~30 mA, more than a pin should give).
#include <Keypad.h>

const char KEYS[4][4] = {
    {'1', '2', '3', 'A'},
    {'4', '5', '6', 'B'},
    {'7', '8', '9', 'C'},
    {'*', '0', '#', 'D'},
};
const byte ROWS[4] = {9, 8, 7, 6};
const byte COLS[4] = {5, 4, 3, 2};
Keypad keypad(makeKeymap(KEYS), ROWS, COLS, 4, 4);
const int BUZZER = A2;
char code[5];
byte len = 0;

void setup() {
  Serial.begin(9600);
  pinMode(BUZZER, OUTPUT);
}

void loop() {
  char k = keypad.getKey();
  if (k == NO_KEY) return;
  Serial.print("key ");
  Serial.println(k);
  if (k != '#') {
    if (len < 4) code[len++] = k;
    return;
  }
  code[len] = '\0';
  bool ok = len == 3 && code[0] == '1' && code[1] == '7' && code[2] == 'D';
  Serial.println(ok ? "open" : "wrong");
  len = 0;
  if (ok) {
    digitalWrite(BUZZER, HIGH);
    delay(150);
    digitalWrite(BUZZER, LOW);
  }
}
