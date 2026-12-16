// HC-SR04 distance in decimetres on a 7-segment display driven by a 74HC595.
const uint8_t TRIG = 9, ECHO = 8, SER = 4, SRCLK = 5, RCLK = 6;
// Segments a..g on Q0..Q6, DP on Q7 (common cathode: 1 = lit).
const uint8_t DIGITS[10] = {0x3F, 0x06, 0x5B, 0x4F, 0x66, 0x6D, 0x7D, 0x07, 0x7F, 0x6F};

void show(uint8_t bits) {
  digitalWrite(RCLK, LOW);
  shiftOut(SER, SRCLK, MSBFIRST, bits);
  digitalWrite(RCLK, HIGH);
}

void setup() {
  Serial.begin(115200);
  pinMode(TRIG, OUTPUT);
  pinMode(ECHO, INPUT);
  pinMode(SER, OUTPUT);
  pinMode(SRCLK, OUTPUT);
  pinMode(RCLK, OUTPUT);
}

void loop() {
  digitalWrite(TRIG, HIGH);
  delayMicroseconds(10);
  digitalWrite(TRIG, LOW);
  unsigned long us = pulseIn(ECHO, HIGH, 30000);
  unsigned long cm = us / 58;
  uint8_t dm = cm / 10 > 9 ? 9 : cm / 10;
  show(DIGITS[dm] | (us == 0 ? 0x80 : 0));  // DP = no echo
  Serial.print("digit ");
  Serial.println(dm);
  delay(100);
}
