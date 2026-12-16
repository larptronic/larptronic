// Two-wheel robot car: an L298N drives two TT gear motors from a 4xAA pack.
// Forward for 1 s, spin in place for 0.5 s, then stop.
const int ENA = 5, IN1 = 7, IN2 = 8;  // left motor
const int ENB = 6, IN3 = 9, IN4 = 10; // right motor

// -1 back, 0 brake, +1 forward, full speed.
void drive(int left, int right) {
  digitalWrite(IN1, left > 0);
  digitalWrite(IN2, left < 0);
  digitalWrite(IN3, right > 0);
  digitalWrite(IN4, right < 0);
}

void setup() {
  Serial.begin(9600);
  int pins[] = {ENA, IN1, IN2, ENB, IN3, IN4};
  for (int p : pins) pinMode(p, OUTPUT);
  digitalWrite(ENA, HIGH);
  digitalWrite(ENB, HIGH);
  Serial.println("forward");
  drive(1, 1);
  delay(1000);
  Serial.println("spin");
  drive(1, -1);
  delay(500);
  Serial.println("stop");
  drive(0, 0);
}

void loop() { delay(1000); }
