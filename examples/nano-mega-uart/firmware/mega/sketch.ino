// Mega side: receives the Nano's readings on Serial1 (RX1 = D19), sets the LED brightness on D44
// (PWM) and reports them, with its own pot on A8, on the USB serial monitor.
int value = 0;

void setup() {
  Serial.begin(9600);
  Serial1.begin(9600);
  pinMode(44, OUTPUT);
}

void loop() {
  while (Serial1.available() > 0) {
    int c = Serial1.read();
    if (c >= '0' && c <= '9') value = value * 10 + (c - '0');
    if (c == '\n') {
      analogWrite(44, value / 4);
      Serial.print("nano ");
      Serial.print(value);
      Serial.print(" A8 ");
      Serial.println(analogRead(A8));
      value = 0;
    }
  }
  delay(10); // a line takes ~5 ms at 9600 baud; the 64-byte RX buffer holds the rest
}
