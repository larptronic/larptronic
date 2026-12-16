// BMP280 (BMP280.h) and MPU-6050 (raw Wire registers) on one I2C bus.
#include <Wire.h>
#include <BMP280.h>

const uint8_t MPU = 0x68;
BMP280 baro;

int16_t word16() {
  int16_t hi = Wire.read();
  return hi << 8 | Wire.read();
}

void setup() {
  Serial.begin(115200);
  Wire.begin();
  if (!baro.begin(0x76)) Serial.println("no BMP280");
  Wire.beginTransmission(MPU);
  Wire.write(0x6B);  // PWR_MGMT_1: wake up
  Wire.write(0);
  Wire.endTransmission();
}

void loop() {
  Wire.beginTransmission(MPU);
  Wire.write(0x3B);
  Wire.endTransmission(false);
  Wire.requestFrom(MPU, (uint8_t)14);
  int16_t ax = word16(), ay = word16(), az = word16(), t = word16();
  word16();
  word16();
  int16_t gz = word16();
  (void)ay;
  (void)t;
  float tilt = atan2(ax, az) * 180.0 / PI;
  Serial.print("T ");
  Serial.print(baro.readTemperature(), 2);
  Serial.print(" C  P ");
  Serial.print(baro.readPressure() / 100.0, 1);
  Serial.print(" hPa  tilt ");
  Serial.print(tilt, 1);
  Serial.print("  gz ");
  Serial.println(gz / 131.0, 1);
  delay(200);
}
