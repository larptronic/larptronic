// Two-joint arm on the 3D bench: pot 1 (A0) sets the shoulder servo (D9), pot 2 (A1) the
// elbow servo (D10); both at 90° hold the arm straight out.
#include <Servo.h>

Servo shoulder, elbow;

void setup() {
  Serial.begin(115200);
  shoulder.attach(9);
  elbow.attach(10);
}

void loop() {
  shoulder.write(map(analogRead(A0), 0, 1023, 0, 180));
  elbow.write(map(analogRead(A1), 0, 1023, 0, 180));
  Serial.print(shoulder.read());
  Serial.print(' ');
  Serial.println(elbow.read());
  delay(250);
}
