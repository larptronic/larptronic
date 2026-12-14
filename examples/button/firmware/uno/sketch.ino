// LED on D9 follows a push button on D2 (active low, internal pull-up).
int last = -1;

void setup() {
  pinMode(2, INPUT_PULLUP);
  pinMode(9, OUTPUT);
  Serial.begin(9600);
}

void loop() {
  int pressed = digitalRead(2) == LOW;
  digitalWrite(9, pressed ? HIGH : LOW);
  if (pressed != last) {
    Serial.println(pressed ? "pressed" : "released");
    last = pressed;
  }
  delay(10);
}
