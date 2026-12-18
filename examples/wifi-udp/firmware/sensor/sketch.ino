// Joins the Wi-Fi network, then broadcasts the pot reading on UDP port 4210 every 250 ms and
// prints each acknowledgement the display sends back to its own port.
#include <WiFi.h>
#include <WiFiUdp.h>

WiFiUDP udp;
unsigned long last = 0;

void setup() {
  Serial.begin(115200);
  WiFi.begin("bench", "secret");
  while (WiFi.status() != WL_CONNECTED) delay(50);
  Serial.print("sensor at ");
  Serial.println(WiFi.localIP());
  udp.begin(4211);
}

void loop() {
  if (millis() - last >= 250) {
    last = millis();
    udp.beginPacket(WiFi.broadcastIP(), 4210);
    udp.print(analogRead(34));
    udp.endPacket();
  }
  if (udp.parsePacket()) {
    char buf[32];
    int n = udp.read(buf, sizeof buf - 1);
    buf[n] = 0;
    Serial.println(buf);
  }
  delay(5);
}
