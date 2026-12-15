from machine import Pin
import time

led = Pin(5, Pin.OUT)
onboard = Pin(2, Pin.OUT)
button = Pin(4, Pin.IN, Pin.PULL_UP)
print('esp32 ready')

was = None
n = 0
while True:
    pressed = button.value() == 0
    if pressed != was:
        print('pressed' if pressed else 'released')
        was = pressed
    led.value(pressed)
    onboard.value(n // 10 % 2)  # on-board LED toggles every 500 ms
    n += 1
    time.sleep_ms(50)
