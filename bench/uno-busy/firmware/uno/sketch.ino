// CPU-bound benchmark: never sleeps, toggles a pin and does integer work every iteration.
unsigned long n = 0;
unsigned long acc = 1;

void setup() {
  pinMode(9, OUTPUT);
  Serial.begin(9600);
}

void loop() {
  for (int i = 0; i < 100; i++) acc = acc * 1103515245UL + 12345UL;
  digitalWrite(9, (acc >> 16) & 1);
  if (++n % 1000 == 0) Serial.println(acc);
}
