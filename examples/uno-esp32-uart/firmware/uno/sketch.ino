// Uno side of a UART link: sends the pot reading every 250 ms on TX (D1, through a 5 V -> 3.3 V
// divider) and follows the ESP32's 'L'/'l' replies on RX (D0) with the on-board LED.
// Serial is also the USB serial monitor, so the readings show there too.
unsigned long last = 0;

void setup() {
  Serial.begin(9600);
  pinMode(LED_BUILTIN, OUTPUT);
}

void loop() {
  while (Serial.available() > 0) {
    int c = Serial.read();
    if (c == 'L') digitalWrite(LED_BUILTIN, HIGH);
    if (c == 'l') digitalWrite(LED_BUILTIN, LOW);
  }
  if (millis() - last >= 250) {
    last = millis();
    Serial.println(analogRead(A0));
  }
}
