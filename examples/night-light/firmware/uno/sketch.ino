// Night light: an LDR divider on A0 senses darkness, a BC547 switches the LED.
const int SENSE = A0;
const int DRIVE = 9;
const int DARK = 300;  // ADC code below which it is "night"
bool on = false;

void setup() {
  pinMode(DRIVE, OUTPUT);
  Serial.begin(9600);
}

void loop() {
  bool dark = analogRead(SENSE) < DARK;
  if (dark != on) {
    on = dark;
    digitalWrite(DRIVE, on ? HIGH : LOW);
    Serial.println(on ? "night: light on" : "day: light off");
  }
  delay(50);
}
