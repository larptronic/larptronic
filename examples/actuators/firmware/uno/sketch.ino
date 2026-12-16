// One pot steers everything: the servo follows it, the motor runs forward above the middle and
// backward below it (faster the further away), and the buzzer pitch rises with it.
#include <Servo.h>

const int ENA = 5, IN1 = 7, IN2 = 8, BUZZER = 3;
Servo arm;

void setup() {
  Serial.begin(115200);
  arm.attach(9);
  pinMode(IN1, OUTPUT);
  pinMode(IN2, OUTPUT);
}

void loop() {
  int pot = analogRead(A0);
  arm.write(map(pot, 0, 1023, 0, 180));
  bool forward = pot >= 512;
  digitalWrite(IN1, forward);
  digitalWrite(IN2, !forward);
  int off = pot - 512;
  analogWrite(ENA, min(255, (off < 0 ? -off : off) / 2));
  tone(BUZZER, 200 + pot);
  Serial.print(arm.read());
  Serial.print(forward ? " fwd " : " rev ");
  Serial.println(200 + pot);
  delay(250);
}
