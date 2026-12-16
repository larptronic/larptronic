// Accurate mode: plain C on the ATmega328P registers (avr-libc), no Arduino core.
// A pot on A0 sets the LED brightness on D9 (timer1 hardware PWM), INT0 counts button presses
// on D2, timer0 keeps a 1 ms clock, and characters typed into the serial monitor come back in
// upper case. Rebuild: scripts/build-avr.sh examples/uno-accurate/firmware/uno/main.c
#include <avr/interrupt.h>
#include <avr/io.h>
#include <stdio.h>

static volatile uint32_t ms;
static volatile uint8_t presses;
static volatile char rx;

ISR(TIMER0_COMPA_vect) { ms++; }
ISR(INT0_vect) { presses++; }
ISR(USART_RX_vect) { rx = UDR0; }

static int put(char c, FILE *f) {
    (void)f;
    loop_until_bit_is_set(UCSR0A, UDRE0);
    UDR0 = c;
    return 0;
}
static FILE out = FDEV_SETUP_STREAM(put, NULL, _FDEV_SETUP_WRITE);

static uint32_t millis(void) {
    cli();
    uint32_t t = ms;
    sei();
    return t;
}

int main(void) {
    TCCR0A = _BV(WGM01); // CTC: 16 MHz / 64 / 250 = 1 kHz
    OCR0A = 249;
    TCCR0B = _BV(CS01) | _BV(CS00);
    TIMSK0 = _BV(OCIE0A);

    UCSR0A = _BV(U2X0);
    UBRR0L = 16; // 115200 baud
    UCSR0B = _BV(RXEN0) | _BV(TXEN0) | _BV(RXCIE0);
    stdout = &out;

    ADMUX = _BV(REFS0); // AVcc reference, A0
    ADCSRA = _BV(ADEN) | _BV(ADPS2) | _BV(ADPS1) | _BV(ADPS0);

    DDRB |= _BV(PB1); // D9 = OC1A, 8-bit fast PWM, 16 MHz / 64 / 256 ≈ 977 Hz
    TCCR1A = _BV(COM1A1) | _BV(WGM10);
    TCCR1B = _BV(WGM12) | _BV(CS11) | _BV(CS10);

    PORTD |= _BV(PD2); // button to GND with the internal pull-up
    EICRA = _BV(ISC01); // falling edge
    EIMSK = _BV(INT0);
    sei();
    printf("accurate mode, ATmega328P @ 16 MHz\n");

    uint32_t next = 0;
    for (;;) {
        if (millis() >= next) {
            ADCSRA |= _BV(ADSC);
            loop_until_bit_is_clear(ADCSRA, ADSC);
            uint16_t a0 = ADC;
            OCR1A = a0 >> 2;
            printf("t=%lu a0=%u presses=%u\n", next, a0, presses);
            next += 250;
        }
        if (rx) {
            char c = rx;
            rx = 0;
            printf("echo %c\n", c >= 'a' && c <= 'z' ? c - 32 : c);
        }
    }
}
