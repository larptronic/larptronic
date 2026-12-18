// Clean-room WiFiUDP (Arduino UDP API) over the simulated network: datagrams go through the
// access point to every board with that IP (or all, for 192.168.4.255) listening on the port.
#pragma once
#include <WiFi.h>

class WiFiUDP : public Print {
  static const int MAX = 1472; // one Ethernet-sized datagram
  uint16_t port_ = 0, out_port_ = 0, rport_ = 0;
  IPAddress out_ip_, rip_;
  uint8_t out_[MAX], in_[MAX + 6];
  int out_len_ = 0, in_len_ = 0, in_pos_ = 0;

 public:
  uint8_t begin(uint16_t port) { stop(); port_ = port; __hal_udp_bind(port, 1); return 1; }
  void stop() { if (port_) __hal_udp_bind(port_, 0); port_ = 0; }
  int beginPacket(IPAddress ip, uint16_t port) { out_ip_ = ip; out_port_ = port; out_len_ = 0; return 1; }
  using Print::write;
  size_t write(uint8_t b) override { return write(&b, 1); }
  size_t write(const uint8_t* buf, size_t n) override {
    size_t k = 0;
    while (k < n && out_len_ < MAX) out_[out_len_++] = buf[k++];
    return k;
  }
  int endPacket() { return __hal_udp_send((uint32_t)out_ip_, out_port_, port_, out_, out_len_); }
  // The next datagram, if one arrived: its size (0 when none).
  int parsePacket() {
    in_len_ = in_pos_ = 0;
    if (!port_ || __hal_udp_available(port_) < 0) return 0;
    int n = __hal_udp_recv(port_, in_, sizeof in_);
    if (n < 0) return 0;
    rip_ = IPAddress(in_[0], in_[1], in_[2], in_[3]);
    rport_ = (uint16_t)(in_[4] << 8 | in_[5]);
    in_len_ = n;
    return n;
  }
  int available() { return in_len_ - in_pos_; }
  int read() { return in_pos_ < in_len_ ? in_[6 + in_pos_++] : -1; }
  int read(uint8_t* buf, size_t n) {
    size_t k = 0;
    while (k < n && in_pos_ < in_len_) buf[k++] = in_[6 + in_pos_++];
    return (int)k;
  }
  int read(char* buf, size_t n) { return read((uint8_t*)buf, n); }
  int peek() { return in_pos_ < in_len_ ? in_[6 + in_pos_] : -1; }
  void flush() {}
  IPAddress remoteIP() { return rip_; }
  uint16_t remotePort() { return rport_; }
};
