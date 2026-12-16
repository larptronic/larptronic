// The button on D2 interrupts the sketch while it sleeps in delay(): each press (falling
// edge, internal pull-up) is counted and toggles the LED on D9 from the handler.
volatile unsigned int presses = 0;
volatile bool led = false;

void onPress() {
  presses++;
  led = !led;
  digitalWrite(9, led);
}

void setup() {
  pinMode(2, INPUT_PULLUP);
  pinMode(9, OUTPUT);
  Serial.begin(115200);
  attachInterrupt(digitalPinToInterrupt(2), onPress, FALLING);
}

void loop() {
  delay(400);
  noInterrupts();
  unsigned int n = presses;
  interrupts();
  Serial.print("presses ");
  Serial.println(n);
}
