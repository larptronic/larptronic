# ESP-NOW light: follows 'on'/'off' frames and acknowledges each one to its sender (unicast).
from machine import Pin
import network
import espnow

def mac_text(mac):
    return ':'.join('%02x' % b for b in mac)

sta = network.WLAN(network.STA_IF)
sta.active(True)
e = espnow.ESPNow()
e.active(True)
led = Pin(5, Pin.OUT)
print('light', mac_text(sta.config('mac')))

while True:
    host, msg = e.recv()
    if msg is None:
        continue
    led.value(msg == b'on')
    try:
        e.add_peer(host)
    except OSError:
        pass  # already a peer
    ok = e.send(host, b'ack ' + msg)
    print('got', msg, 'from', mac_text(host), 'acked' if ok else 'no ack')
