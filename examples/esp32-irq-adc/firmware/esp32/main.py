# Button presses counted by Pin.irq; a Timer samples an MCP3008 (CH0 = pot) over SPI every
# 250 ms. Both callbacks are soft IRQs: they run between bytecodes or inside time.sleep.
from machine import Pin, SPI, Timer
import time

cs = Pin(5, Pin.OUT, value=1)
spi = SPI(2, 1_000_000)  # SCK 18, MOSI 23, MISO 19
presses = 0
reading = 0

def read_adc(ch):
    buf = bytearray(3)
    cs.off()
    spi.write_readinto(bytes([0x01, 0x80 | ch << 4, 0]), buf)
    cs.on()
    return (buf[1] & 3) << 8 | buf[2]

def on_press(pin):
    global presses
    presses += 1

def on_tick(t):
    global reading
    reading = read_adc(0)

Pin(4, Pin.IN, Pin.PULL_UP).irq(handler=on_press, trigger=Pin.IRQ_FALLING)
Timer(0, mode=Timer.PERIODIC, period=250, callback=on_tick)

while True:
    time.sleep_ms(500)
    print("presses", presses, "adc", reading)
