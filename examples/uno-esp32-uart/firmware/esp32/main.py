# ESP32 side: reads pot values from the Uno on UART2 (RX2/TX2) and answers 'L' (LED on) when
# a value is above the threshold, 'l' otherwise. Type a new threshold in this board's serial
# monitor (UART0), e.g. "900" + Enter.
from machine import UART
import time

link = UART(2, baudrate=9600)
console = UART(0, baudrate=115200)
threshold = 512
rx = b''
typed = b''
print('esp32 ready, threshold', threshold)

while True:
    data = link.read()
    if data:
        rx += data
        while b'\n' in rx:
            line, rx = rx.split(b'\n', 1)
            value = int(line.strip())
            on = value > threshold
            link.write(b'L' if on else b'l')
            print('pot', value, 'led', 'on' if on else 'off')
    data = console.read()
    if data:
        typed += data
        while b'\n' in typed:
            line, typed = typed.split(b'\n', 1)
            threshold = int(line.strip())
            print('threshold', threshold)
    time.sleep_ms(5)
