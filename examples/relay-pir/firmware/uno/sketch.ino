// PIR motion switches a 9 V lamp through an active-low relay module; RGB LED shows the state.
const uint8_t PIR = 2, RELAY = 7, R = 9, G = 10, B = 11;

void color(uint8_t r, uint8_t g, uint8_t b) {
  analogWrite(R, r);
  analogWrite(G, g);
  analogWrite(B, b);
}

void setup() {
  Serial.begin(115200);
  pinMode(PIR, INPUT);
  digitalWrite(RELAY, HIGH);  // off before it becomes an output
  pinMode(RELAY, OUTPUT);
  color(0, 64, 0);
}

void loop() {
  static int last = -1;
  int motion = digitalRead(PIR);
  if (motion != last) {
    last = motion;
    digitalWrite(RELAY, motion ? LOW : HIGH);
    if (motion) color(255, 0, 0); else color(0, 64, 0);
    Serial.println(motion ? "motion: lamp on" : "idle: lamp off");
  }
  delay(20);
}
