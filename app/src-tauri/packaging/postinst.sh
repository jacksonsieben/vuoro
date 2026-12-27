#!/bin/sh
# Load i2c-dev and apply the uaccess rule now, so DDC/CI works without a reboot.
modprobe i2c-dev 2>/dev/null || true
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload 2>/dev/null || true
  udevadm trigger --subsystem-match=i2c-dev --action=change 2>/dev/null || true
fi
exit 0
