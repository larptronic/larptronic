// Two-wheel robot car: an L298N drives two TT gear motors from a 4xAA pack.
// Forward for 1 s, spin in place for 0.5 s, then stop. A KY-040 encoder on the left
// wheel counts detents (20 per turn); an MPU-6050 on the chassis reports the yaw rate.
#include <Wire.h>

const int ENA = 5, IN1 = 7, IN2 = 8;  // left motor
const int ENB = 6, IN3 = 9, IN4 = 10; // right motor
const int CLK = 2, DT = 3;            // left wheel encoder
const uint8_t MPU = 0x68;

volatile long ticks = 0;

void onClk() { ticks += digitalRead(DT) == HIGH ? 1 : -1; } // CLK falling

// -1 back, 0 brake, +1 forward, full speed.
void drive(int left, int right) {
  digitalWrite(IN1, left > 0);
  digitalWrite(IN2, left < 0);
  digitalWrite(IN3, right > 0);
  digitalWrite(IN4, right < 0);
}

// Yaw rate (°/s): gyro z, the chip lying flat.
float yawRate() {
  Wire.beginTransmission(MPU);
  Wire.write(0x47);
  Wire.endTransmission(false);
  Wire.requestFrom(MPU, (uint8_t)2);
  int16_t hi = Wire.read();
  return (int16_t)(hi << 8 | Wire.read()) / 131.0;
}

void setup() {
  Serial.begin(9600);
  Wire.begin();
  Wire.beginTransmission(MPU);
  Wire.write(0x6B); // PWR_MGMT_1: wake up
  Wire.write(0);
  Wire.endTransmission();
  int pins[] = {ENA, IN1, IN2, ENB, IN3, IN4};
  for (int p : pins) pinMode(p, OUTPUT);
  digitalWrite(ENA, HIGH);
  digitalWrite(ENB, HIGH);
  attachInterrupt(digitalPinToInterrupt(CLK), onClk, FALLING);
}

void loop() {
  unsigned long t = millis();
  if (t < 1000) drive(1, 1);
  else if (t < 1500) drive(1, -1);
  else drive(0, 0);
  static unsigned long next = 0;
  if (t >= next) {
    next += 250;
    Serial.print(t < 1000 ? "forward" : t < 1500 ? "spin" : "stop");
    Serial.print(" enc ");
    Serial.print(ticks);
    Serial.print(" yaw ");
    Serial.println(yawRate(), 0);
  }
  delay(5);
}
