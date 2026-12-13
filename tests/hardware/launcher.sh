#!/bin/sh
# Stands in for the launcher that asks the graphics drivers. It is started through a link, and
# `driver.sh` beside that link says what the drivers do. This file itself is never written while
# tests run: a program that is still open for writing cannot be started.
exec /bin/sh "${0%/*}/driver.sh" "$@"
