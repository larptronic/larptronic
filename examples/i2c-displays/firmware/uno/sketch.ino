// Reads an LM75A temperature sensor and shows it on a 16x2 LCD and a 128x64 OLED, all on one
// I2C bus (A4 = SDA, A5 = SCL). Change the sensor's temperature live to see both displays follow.
#include <Wire.h>
#include <LiquidCrystal_I2C.h>
#include <SSD1306.h>

LiquidCrystal_I2C lcd(0x27, 16, 2);
SSD1306 oled(128, 64);

// LM75A temperature register: 11-bit two's complement, 0.125 °C per step, left-aligned.
float readTemp() {
  Wire.beginTransmission(0x48);
  Wire.write(0x00);
  if (Wire.endTransmission(false) != 0) return -999;
  Wire.requestFrom(0x48, 2);
  int16_t raw = Wire.read() << 8 | Wire.read();
  return (raw >> 5) * 0.125;
}

void setup() {
  Serial.begin(9600);
  lcd.init();
  lcd.backlight();
  lcd.print("Temperature:");
  oled.begin(SSD1306_SWITCHCAPVCC, 0x3C);
  Wire.setClock(400000); // after begin(), which resets 100 kHz: a full OLED frame in ~25 ms
  oled.setTextColor(WHITE, BLACK);
  oled.print("LM75A");
  oled.drawRect(0, 12, 128, 52, WHITE);
}

void loop() {
  float t = readTemp();
  Serial.println(t, 1);
  lcd.setCursor(0, 1);
  lcd.print(t, 1);
  lcd.write(0xDF); // degree sign in the HD44780 character set
  lcd.print("C  ");
  oled.setTextSize(2);
  oled.setCursor(16, 30);
  oled.print(t, 1);
  oled.print(" C ");
  oled.display();
  delay(500);
}
