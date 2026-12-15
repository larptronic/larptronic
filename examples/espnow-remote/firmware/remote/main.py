# ESP-NOW remote: broadcasts the button state, prints the light's replies.
# No wire between the boards: frames go over the simulated 2.4 GHz channel.
from machine import Pin
import network
import espnow
import time

def mac_text(mac):
    return ':'.join('%02x' % b for b in mac)

sta = network.WLAN(network.STA_IF)
sta.active(True)  # ESP-NOW needs the Wi-Fi interface up
e = espnow.ESPNow()
e.active(True)
BROADCAST = b'\xff' * 6
e.add_peer(BROADCAST)
button = Pin(4, Pin.IN, Pin.PULL_UP)
print('remote', mac_text(sta.config('mac')))

was = False
while True:
    pressed = button.value() == 0
    if pressed != was:
        was = pressed
        e.send(BROADCAST, b'on' if pressed else b'off')
        print('sent', 'on' if pressed else 'off')
    host, msg = e.recv(0)
    if msg:
        print('reply', msg, 'from', mac_text(host))
    time.sleep_ms(20)
