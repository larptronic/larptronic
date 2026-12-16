// An MCP3008 reads a pot on CH0 over SPI (DOUT -> MISO D12, CS D9); a MAX7219 matrix on
// the same bus (CS D10) shows the reading as a bar graph, one row per 1/8 of full scale.
#include <SPI.h>

const byte ADC_CS = 9, MATRIX_CS = 10;

void send(byte reg, byte value) {
  digitalWrite(MATRIX_CS, LOW);
  SPI.transfer(reg);
  SPI.transfer(value);
  digitalWrite(MATRIX_CS, HIGH);
}

// Start bit, single-ended channel, then 10 bits: the usual three-byte exchange.
int readAdc(byte ch) {
  digitalWrite(ADC_CS, LOW);
  SPI.transfer(0x01);
  byte hi = SPI.transfer(0x80 | ch << 4);
  byte lo = SPI.transfer(0);
  digitalWrite(ADC_CS, HIGH);
  return (hi & 3) << 8 | lo;
}

void setup() {
  Serial.begin(115200);
  pinMode(ADC_CS, OUTPUT);
  digitalWrite(ADC_CS, HIGH);
  SPI.begin();
  send(0x0f, 0);
  send(0x09, 0);
  send(0x0b, 7);
  send(0x0a, 4);
  send(0x0c, 1);
}

void loop() {
  int v = readAdc(0);
  byte rows = (v + 64) / 128; // 0..8 lit rows
  for (byte r = 0; r < 8; r++) send(r + 1, r < rows ? 0xff : 0x00);
  Serial.print("adc ");
  Serial.println(v);
  delay(400);
}
