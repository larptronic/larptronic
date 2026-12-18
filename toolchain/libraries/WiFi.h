// Clean-room subset of Arduino-ESP32's WiFi (station mode) on the simulated access point:
// any SSID and password join it after a fixed delay; the board gets 192.168.4.x.
// shortcut: no scan, AP mode, events, TCP (WiFiClient/WiFiServer) or DNS (hostByName);
// add them with a TCP model.
#pragma once
#include <Arduino.h>

class IPAddress : public Printable {
  uint8_t b_[4] = {0, 0, 0, 0};

 public:
  IPAddress() = default;
  IPAddress(uint8_t a, uint8_t b, uint8_t c, uint8_t d) : b_{a, b, c, d} {}
  IPAddress(uint32_t v) { for (int i = 0; i < 4; i++) b_[i] = (uint8_t)(v >> (8 * i)); }
  operator uint32_t() const { return b_[0] | b_[1] << 8 | b_[2] << 16 | (uint32_t)b_[3] << 24; }
  uint8_t operator[](int i) const { return b_[i]; }
  uint8_t& operator[](int i) { return b_[i]; }
  bool operator==(const IPAddress& o) const { return (uint32_t)*this == (uint32_t)o; }
  size_t printTo(Print& p) const override {
    size_t n = 0;
    for (int i = 0; i < 4; i++) {
      if (i) n += p.print('.');
      n += p.print((unsigned)b_[i]);
    }
    return n;
  }
};

typedef enum { WL_IDLE_STATUS = 0, WL_CONNECTED = 3, WL_DISCONNECTED = 6 } wl_status_t;
typedef enum { WIFI_OFF = 0, WIFI_STA = 1, WIFI_AP = 2, WIFI_AP_STA = 3 } wifi_mode_t;

class WiFiClass {
 public:
  bool mode(wifi_mode_t m) { if (m == WIFI_OFF) disconnect(); return true; }
  wl_status_t begin(const char*, const char* = nullptr) { __hal_wifi_connect(1); return status(); }
  bool disconnect(bool = false) { __hal_wifi_connect(0); return true; }
  wl_status_t status() { return (wl_status_t)__hal_wifi_status(); }
  bool isConnected() { return status() == WL_CONNECTED; }
  IPAddress localIP() { return IPAddress((uint32_t)__hal_wifi_ip()); }
  IPAddress broadcastIP() { return IPAddress(192, 168, 4, 255); }
};
inline WiFiClass WiFi;
