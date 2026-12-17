// Line follower: two TCRT5000 boards look down either side of a black tape line on white
// card. A board's DO goes high over the tape; the car then stops the wheel on that side to
// turn back over the line, and drives straight while both see white. The tape veers left.
const int ENA = 5, IN1 = 7, IN2 = 8;  // left motor
const int ENB = 6, IN3 = 9, IN4 = 10; // right motor
const int EYE_L = 2, EYE_R = 3;       // DO: HIGH over black

// Per wheel: 1 forward, 0 brake.
void drive(int left, int right) {
  digitalWrite(IN1, left > 0);
  digitalWrite(IN2, LOW);
  digitalWrite(IN3, right > 0);
  digitalWrite(IN4, LOW);
}

void setup() {
  Serial.begin(9600);
  int pins[] = {ENA, IN1, IN2, ENB, IN3, IN4};
  for (int p : pins) pinMode(p, OUTPUT);
  pinMode(EYE_L, INPUT);
  pinMode(EYE_R, INPUT);
  digitalWrite(ENA, HIGH);
  digitalWrite(ENB, HIGH);
}

unsigned long turns_l = 0, turns_r = 0;
int last = 0;

void loop() {
  bool l = digitalRead(EYE_L), r = digitalRead(EYE_R);
  int now = l && !r ? -1 : r && !l ? 1 : 0;
  if (now == -1) drive(0, 1);
  else if (now == 1) drive(1, 0);
  else drive(1, 1);
  if (now != last && now == -1) turns_l++;
  if (now != last && now == 1) turns_r++;
  last = now;
  static unsigned long next = 0;
  if (millis() >= next) {
    next += 500;
    Serial.print("turns L ");
    Serial.print(turns_l);
    Serial.print(" R ");
    Serial.println(turns_r);
  }
  delay(2);
}
