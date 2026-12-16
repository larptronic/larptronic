// 28BYJ-48 + ULN2003: the pot picks the target angle (0-360°), the motor steps there at 10 rpm.
#include <Stepper.h>

const int STEPS = 2048;              // full steps per output turn
Stepper motor(STEPS, 8, 10, 9, 11);  // IN1, IN3, IN2, IN4
long pos = 0;

void setup() {
  Serial.begin(115200);
  motor.setSpeed(10);
}

void loop() {
  long target = (long)analogRead(A0) * STEPS / 1024;
  if (abs(target - pos) > 8) {  // ignore a few LSB of ADC noise
    motor.step(target - pos);
    pos = target;
    Serial.print("at ");
    Serial.print(pos * 360 / STEPS);
    Serial.println(" deg");
  }
  delay(100);
}
