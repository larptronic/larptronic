// PID line follower: two TCRT5000 boards sit over the two edges of a black tape line, each
// half on the tape when the car is centred. Their AO rises over black, so left minus right is
// how far the car has drifted right of the line. A PD loop trims the two wheels' PWM to steer
// back smoothly, instead of stopping a wheel as the DO version does. The tape veers left.
const int ENA = 5, IN1 = 7, IN2 = 8;  // left motor
const int ENB = 6, IN3 = 9, IN4 = 10; // right motor
const int EYE_L = A0, EYE_R = A1;     // AO: higher over black

const int BASE = 170;                 // PWM at no error
const float KP = 0.6, KD = 4.0;       // per ADC count of error

int last = 0;

void setup() {
  Serial.begin(9600);
  int pins[] = {ENA, IN1, IN2, ENB, IN3, IN4};
  for (int p : pins) pinMode(p, OUTPUT);
  digitalWrite(IN1, HIGH);
  digitalWrite(IN3, HIGH);
}

void loop() {
  int err = analogRead(EYE_L) - analogRead(EYE_R); // > 0: line to the left
  float turn = KP * err + KD * (err - last);
  last = err;
  analogWrite(ENA, constrain(BASE - turn, 0, 255));
  analogWrite(ENB, constrain(BASE + turn, 0, 255));
  static unsigned long next = 0;
  if (millis() >= next) {
    next += 100;
    Serial.print("err ");
    Serial.println(err);
  }
  delay(2);
}
