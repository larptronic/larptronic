// Listens on UDP port 4210, prints each reading with its sender, and acknowledges it.
#include <WiFi.h>
#include <WiFiUdp.h>

WiFiUDP udp;
int count = 0;

void setup() {
  Serial.begin(115200);
  WiFi.begin("bench", "secret");
  while (WiFi.status() != WL_CONNECTED) delay(50);
  Serial.print("display at ");
  Serial.println(WiFi.localIP());
  udp.begin(4210);
}

void loop() {
  if (udp.parsePacket()) {
    char buf[16];
    int n = udp.read(buf, sizeof buf - 1);
    buf[n] = 0;
    Serial.print(buf);
    Serial.print(" from ");
    Serial.println(udp.remoteIP());
    udp.beginPacket(udp.remoteIP(), udp.remotePort());
    udp.print("ack ");
    udp.print(++count);
    udp.endPacket();
  }
  delay(5);
}
