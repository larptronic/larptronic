// Enables the user-defined blinker after 500 ms and counts its rising edges on D2.
unsigned long last = 0;
int count = 0;
int prev = 0;
bool enabled = false;

void setup() {
  Serial.begin(9600);
  pinMode(7, OUTPUT);
  pinMode(2, INPUT);
}

void loop() {
  if (!enabled && millis() >= 500) {
    digitalWrite(7, HIGH);
    enabled = true;
  }
  int v = digitalRead(2);
  if (v && !prev) count++;
  prev = v;
  if (millis() - last >= 1000) {
    last = millis();
    Serial.println(count);
  }
}
