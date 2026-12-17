// Geared arm on the 3D bench: an SG90 turns a pinion that meshes with the arm's gear at
// -0.5, so the arm swings half as far, the other way. Hold level for 0.5 s, then turn the
// servo to 150 degrees (+60): the arm settles 30 degrees down.
#include <Servo.h>

Servo servo;

void setup() {
  Serial.begin(115200);
  servo.attach(9);
  servo.write(90);
}

void loop() {
  servo.write(millis() < 500 ? 90 : 150);
  Serial.println(servo.read());
  delay(250);
}
