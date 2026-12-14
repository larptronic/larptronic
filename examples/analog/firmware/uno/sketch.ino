void setup() {
  Serial.begin(9600);
}

void loop() {
  int raw = analogRead(A0);
  Serial.print(raw);
  Serial.print(" ");
  Serial.println(raw * (5.0 / 1023.0));
  delay(250);
}
