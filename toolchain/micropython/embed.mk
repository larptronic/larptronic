# Generates the MicroPython embed package for this port (see scripts/build-micropython.sh).
SRC_QSTR += $(CURDIR)/lt_port.c
include $(MICROPYTHON_TOP)/ports/embed/embed.mk
