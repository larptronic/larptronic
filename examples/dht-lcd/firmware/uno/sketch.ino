// DHT22 temperature and humidity on serial and on a 16x2 I2C LCD, every 2 s.
#include <DHT.h>
#include <LiquidCrystal_I2C.h>

DHT dht(2, DHT22);
LiquidCrystal_I2C lcd(0x27, 16, 2);

void setup() {
  Serial.begin(115200);
  dht.begin();
  lcd.init();
  lcd.backlight();
}

void loop() {
  float t = dht.readTemperature(), h = dht.readHumidity();
  lcd.setCursor(0, 0);
  if (isnan(t)) {
    Serial.println("sensor error");
    lcd.print("sensor error    ");
  } else {
    Serial.print("T ");
    Serial.print(t, 1);
    Serial.print(" C  RH ");
    Serial.print(h, 1);
    Serial.println(" %");
    lcd.print("T ");
    lcd.print(t, 1);
    lcd.print(" C    ");
    lcd.setCursor(0, 1);
    lcd.print("RH ");
    lcd.print(h, 1);
    lcd.print(" %   ");
  }
  delay(2000);
}
