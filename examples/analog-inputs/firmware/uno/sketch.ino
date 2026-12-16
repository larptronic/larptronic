// Input modules: joystick (A0, A1, SW D4), KY-040 encoder (CLK D2, DT D3, SW D5),
// soil probe (AO A2, DO D6) and water level (A3); a status line every 250 ms.
int pos = 0;
int lastClk = HIGH;
unsigned long next = 250;

void setup() {
  Serial.begin(9600);
  pinMode(2, INPUT);
  pinMode(3, INPUT);
  pinMode(4, INPUT_PULLUP);
  pinMode(5, INPUT_PULLUP);
  pinMode(6, INPUT);
}

void loop() {
  int clk = digitalRead(2);
  if (clk != lastClk && clk == LOW) pos += digitalRead(3) == HIGH ? 1 : -1;  // count on CLK falling
  lastClk = clk;
  if (millis() < next) return;
  next += 250;
  Serial.print("joy ");
  Serial.print(analogRead(A0));
  Serial.print(',');
  Serial.print(analogRead(A1));
  Serial.print(digitalRead(4) == LOW ? " down" : " up");
  Serial.print("  enc ");
  Serial.print(pos);
  Serial.print(digitalRead(5) == LOW ? " down" : " up");
  Serial.print("  soil ");
  Serial.print(analogRead(A2));
  Serial.print(digitalRead(6) == LOW ? " wet" : " dry");
  Serial.print("  water ");
  Serial.println(analogRead(A3));
}
