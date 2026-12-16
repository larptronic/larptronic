# Scans the I2C bus, then shows the LM75A temperature as a bar across the OLED (raw SSD1306
# commands: this port has no framebuf module). SDA on GPIO21, SCL on GPIO22.
from machine import I2C, Pin
import time

i2c = I2C(0, scl=Pin(22), sda=Pin(21), freq=400000)
print("found", [hex(a) for a in i2c.scan()])

OLED = 0x3C
# Charge pump on, horizontal addressing, upright mounting, display on.
i2c.writeto(OLED, bytes([0x00, 0x8D, 0x14, 0x20, 0x00, 0xA1, 0xC8, 0xAF]))

def bar(width):
    # Page 3 (rows 24-31), columns 0-127: `width` lit columns, the rest dark.
    i2c.writeto(OLED, bytes([0x00, 0x21, 0, 127, 0x22, 3, 3]))
    i2c.writeto(OLED, bytes([0x40]) + bytes([0xFF] * width + [0x00] * (128 - width)))

while True:
    raw = i2c.readfrom_mem(0x48, 0, 2)
    t = ((raw[0] << 8 | raw[1]) - (65536 if raw[0] & 0x80 else 0)) / 256
    print("temp", t)
    bar(max(0, min(128, int(t * 2))))
    time.sleep_ms(500)
