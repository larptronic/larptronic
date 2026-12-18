// An ESP32 on a 2S LiPo (VIN, not USB): each boot flashes the LED for 100 ms, reports, then
// deep-sleeps for 900 ms. Deep sleep powers the chip off, so every wake runs setup() again and
// millis() starts over; the battery sees ~50 mA awake and ~10 mA asleep.
void setup() {
  pinMode(13, OUTPUT);
  Serial.begin(115200);
  Serial.print("awake at ");
  Serial.println(millis());
  digitalWrite(13, HIGH);
  delay(100);
  digitalWrite(13, LOW);
  esp_deep_sleep(900000);
}

void loop() {}
