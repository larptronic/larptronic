// Obstacle car: drives ahead until its IR obstacle module (OUT low) sees the wall, then brakes,
// backs off and spins away. The module's reach shrinks for dark surfaces, which reflect less.
const int ENA = 5, IN1 = 7, IN2 = 8;  // left motor
const int ENB = 6, IN3 = 9, IN4 = 10; // right motor
const int IR = 2;                     // OUT: LOW near an obstacle

// Per wheel: -1 back, 0 brake, +1 forward.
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
  pinMode(IR, INPUT);
  digitalWrite(ENA, HIGH);
  digitalWrite(ENB, HIGH);
}

void loop() {
  if (digitalRead(IR) == LOW) {
    Serial.print("obstacle at ");
    Serial.print(millis());
    Serial.println(" ms");
    drive(0, 0); // brake first: reversing at full speed tips the car onto its nose
    delay(150);
    drive(-1, -1);
    delay(300);
    drive(-1, 1); // spin left
    delay(400);
    Serial.println("clear");
  }
  drive(1, 1);
  delay(2);
}
