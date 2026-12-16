#!/usr/bin/env bash
# Builds accurate-mode firmware: each given C file → Intel HEX next to it (main.c → firmware.hex,
# other.c → other.hex). Needs avr-gcc + avr-libc (e.g. apt install gcc-avr avr-libc).
# Usage: scripts/build-avr.sh examples/uno-accurate/firmware/uno/main.c crates/mcu-accurate/tests/fw/*.c
set -euo pipefail
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for c in "$@"; do
  name=$(basename "$c" .c)
  hex="$(dirname "$c")/$([ "$name" = main ] && echo firmware || echo "$name").hex"
  avr-gcc -mmcu=atmega328p -Os -DF_CPU=16000000UL -Wall -o "$tmp/$name.elf" "$c"
  avr-objcopy -O ihex -R .eeprom "$tmp/$name.elf" "$hex"
  echo "$hex"
done
