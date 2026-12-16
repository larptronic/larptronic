// Interrupt-driven peripherals: timer0 1 ms tick, USART0 RX interrupt + polled TX at 115200
// (U2X), ADC on A0, timer1 8-bit fast PWM on D9 following the ADC, INT0 (D2) falling edges,
// a pin-change interrupt on D4 and EEPROM.
#include <avr/eeprom.h>
#include <avr/interrupt.h>
#include <avr/io.h>
#include <stdio.h>

static volatile uint32_t ms;
static volatile uint8_t presses, changes;
static volatile char rx[16];
static volatile uint8_t rx_n;

ISR(TIMER0_COMPA_vect) { ms++; }
ISR(INT0_vect) { presses++; }
ISR(PCINT2_vect) { changes++; }
ISR(USART_RX_vect) {
    char c = UDR0;
    if (rx_n < sizeof rx) rx[rx_n++] = c;
}

static int put(char c, FILE *f) {
    (void)f;
    loop_until_bit_is_set(UCSR0A, UDRE0);
    UDR0 = c;
    return 0;
}
static FILE out = FDEV_SETUP_STREAM(put, NULL, _FDEV_SETUP_WRITE);

static uint16_t adc(uint8_t ch) {
    ADMUX = _BV(REFS0) | ch;
    ADCSRA |= _BV(ADSC);
    loop_until_bit_is_clear(ADCSRA, ADSC);
    return ADC;
}

static uint32_t now(void) {
    cli();
    uint32_t t = ms;
    sei();
    return t;
}

int main(void) {
    TCCR0A = _BV(WGM01); // CTC, 16 MHz / 64 / 250 = 1 kHz
    OCR0A = 249;
    TCCR0B = _BV(CS01) | _BV(CS00);
    TIMSK0 = _BV(OCIE0A);

    UCSR0A = _BV(U2X0);
    UBRR0L = 16; // 115200 (2.1 % fast)
    UCSR0B = _BV(RXEN0) | _BV(TXEN0) | _BV(RXCIE0);
    stdout = &out;

    ADCSRA = _BV(ADEN) | _BV(ADPS2) | _BV(ADPS1) | _BV(ADPS0);
    DDRB |= _BV(PB1); // D9 = OC1A
    TCCR1A = _BV(COM1A1) | _BV(WGM10);
    TCCR1B = _BV(WGM12) | _BV(CS11) | _BV(CS10);

    PORTD |= _BV(PD2); // INT0 with pull-up
    EICRA = _BV(ISC01);
    EIMSK = _BV(INT0);
    PCMSK2 = _BV(PCINT20); // D4
    PCICR = _BV(PCIE2);

    uint8_t boots = eeprom_read_byte((uint8_t *)0) + 1;
    eeprom_write_byte((uint8_t *)0, boots);
    sei();
    printf("boot %u\n", boots);

    uint32_t next = 250;
    for (;;) {
        if (now() >= next) {
            uint16_t a = adc(0);
            OCR1A = a >> 2;
            printf("t=%lu a0=%u int0=%u pc=%u\n", next, a, presses, changes);
            next += 250;
        }
        if (rx_n) {
            cli();
            uint8_t n = rx_n;
            char buf[16];
            for (uint8_t i = 0; i < n; i++) buf[i] = rx[i];
            rx_n = 0;
            sei();
            for (uint8_t i = 0; i < n; i++) putchar(buf[i] >= 'a' && buf[i] <= 'z' ? buf[i] - 32 : buf[i]);
        }
    }
}
