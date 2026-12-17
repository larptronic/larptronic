// Sonar car: drives towards a wall, ranging it with an HC-SR04 on the front every 20 ms,
// and brakes once it reads under 15 cm. The bench feeds the module the distance from its
// face to whatever lies ahead.
const int ENA = 5, IN1 = 7, IN2 = 8;  // left motor
const int ENB = 6, IN3 = 9, IN4 = 10; // right motor
const int TRIG = 11, ECHO = 12;

bool stopped = false;

// -1 back, 0 brake, +1 forward, full speed.
void drive(int left, int right) {
  digitalWrite(IN1, left > 0);
  digitalWrite(IN2, left < 0);
  digitalWrite(IN3, right > 0);
  digitalWrite(IN4, right < 0);
}

// Distance in cm, 999 without an echo.
float range() {
  digitalWrite(TRIG, HIGH);
  delayMicroseconds(10);
  digitalWrite(TRIG, LOW);
  unsigned long us = pulseIn(ECHO, HIGH, 30000);
  return us ? us / 58.3 : 999;
}

void setup() {
  Serial.begin(9600);
  int pins[] = {ENA, IN1, IN2, ENB, IN3, IN4, TRIG};
  for (int p : pins) pinMode(p, OUTPUT);
  pinMode(ECHO, INPUT);
  digitalWrite(ENA, HIGH);
  digitalWrite(ENB, HIGH);
}

void loop() {
  float cm = range();
  if (!stopped && cm < 15) {
    drive(0, 0);
    stopped = true;
    Serial.print("brake at ");
    Serial.print(cm, 1);
    Serial.println(" cm");
  } else if (!stopped) {
    drive(1, 1);
  }
  static unsigned long next = 0;
  if (millis() >= next) {
    next += 200;
    Serial.print(cm, 1);
    Serial.println(" cm");
  }
  delay(20);
}
