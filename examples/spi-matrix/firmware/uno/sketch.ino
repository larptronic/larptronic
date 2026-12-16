// A heart scrolls across an 8×8 LED matrix driven by a MAX7219 over SPI
// (DIN = MOSI D11, CLK = SCK D13, CS = D10).
#include <SPI.h>

const byte CS = 10;
const byte heart[8] = {0x00, 0x66, 0xff, 0xff, 0x7e, 0x3c, 0x18, 0x00};

// One 16-bit word: register, then value; the MAX7219 latches it when CS rises.
void send(byte reg, byte value) {
  digitalWrite(CS, LOW);
  SPI.transfer(reg);
  SPI.transfer(value);
  digitalWrite(CS, HIGH);
}

void setup() {
  Serial.begin(115200);
  SPI.begin();
  send(0x0f, 0); // display test off
  send(0x09, 0); // no digit decoding: raw rows
  send(0x0b, 7); // scan all 8 rows
  send(0x0a, 4); // intensity
  send(0x0c, 1); // leave shutdown
}

byte frame = 0;

void loop() {
  byte s = frame % 8;
  for (byte r = 0; r < 8; r++) send(r + 1, heart[r] >> s | heart[r] << (8 - s));
  Serial.print("frame ");
  Serial.println(frame);
  frame++;
  delay(300);
}
