#!/usr/bin/env bash
# Builds the virtual mouse into the folder given.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
wayland-scanner client-header "$here/virtual-pointer.xml" "$1/virtual-pointer.h"
wayland-scanner private-code "$here/virtual-pointer.xml" "$1/virtual-pointer.c"
cc -w -I"$1" -o "$1/pointer" "$here/pointer.c" "$1/virtual-pointer.c" -lwayland-client
