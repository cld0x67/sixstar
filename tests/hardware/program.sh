#!/bin/sh
# Stands in for a program of the computer in a folder. It is started through a link, and the file
# beside that link, its name with `.sh` added, says what the program does. This file itself is never
# written while tests run: a program that is still open for writing cannot be started.
exec /bin/sh "$0.sh" "$@"
