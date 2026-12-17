// Bumper car: drives forward until a lever microswitch on its front bumper hits the wall,
// then backs off for 0.4 s, turns for 0.3 s and stops. The switch's NO contact pulls D4 low.
const int ENA = 5, IN1 = 7, IN2 = 8;  // left motor
const int ENB = 6, IN3 = 9, IN4 = 10; // right motor
const int BUMP = 4;

enum State { FORWARD, BACK, TURN, STOP } state = FORWARD;
unsigned long since = 0;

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
  pinMode(BUMP, INPUT_PULLUP);
  digitalWrite(ENA, HIGH);
  digitalWrite(ENB, HIGH);
}

void loop() {
  unsigned long t = millis();
  switch (state) {
  case FORWARD:
    drive(1, 1);
    if (digitalRead(BUMP) == LOW) {
      Serial.print("bump at ");
      Serial.println(t);
      state = BACK;
      since = t;
    }
    break;
  case BACK:
    drive(-1, -1);
    if (t - since >= 400) {
      Serial.print(digitalRead(BUMP) == LOW ? "still pressed" : "clear");
      Serial.println(" turn");
      state = TURN;
      since = t;
    }
    break;
  case TURN:
    drive(1, -1);
    if (t - since >= 300) {
      Serial.println("stop");
      state = STOP;
    }
    break;
  case STOP:
    drive(0, 0);
    break;
  }
  delay(5);
}
