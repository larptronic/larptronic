// Busy-wait blink: _delay_ms is cycle-counted, so toggles land at exact cycle counts.
#include <avr/io.h>
#include <util/delay.h>

int main(void) {
    DDRB |= _BV(PB5); // D13
    for (;;) {
        PINB = _BV(PB5); // writing 1 to PINx toggles the pin
        _delay_ms(500);
    }
}
