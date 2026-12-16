// Nano side: reads the pot on A7 (an analog-only pin the UNO does not have) and sends the
// reading to the Mega every 200 ms on TX (D1). Serial is also the Nano's USB serial monitor.
unsigned long last = 0;

void setup() {
  Serial.begin(9600);
}

void loop() {
  if (millis() - last >= 200) {
    last = millis();
    Serial.println(analogRead(A7));
  }
}
