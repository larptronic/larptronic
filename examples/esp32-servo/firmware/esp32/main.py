# The pot on D34 sets the servo angle: 0.5-2.5 ms pulses every 20 ms from machine.PWM.
from machine import Pin, ADC, PWM
import time

pot = ADC(Pin(34))
arm = PWM(Pin(13), freq=50)
last = None
while True:
    angle = pot.read_u16() * 180 // 65535
    arm.duty_ns(500_000 + angle * 2_000_000 // 180)
    if angle != last:
        print('angle', angle)
        last = angle
    time.sleep_ms(100)
