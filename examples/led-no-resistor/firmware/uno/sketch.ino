// Two classic mistakes: LED with no series resistor, and a button input with no pull-down.
void setup() {
  pinMode(9, OUTPUT);
  pinMode(2, INPUT);
  digitalWrite(9, HIGH);
}

void loop() {
  digitalRead(2);
  delay(100);
}
