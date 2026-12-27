#!/bin/sh
# Installs Send, or updates it. See the README.
here=$(cd "$(dirname "$0")" && pwd)
case "$(uname -s)" in
  Linux) exec bash "$here/linux/install.sh" "$@" ;;
  Darwin) exec bash "$here/mac/install.sh" "$@" ;;
  *) echo "Send works on Linux and macOS."; exit 1 ;;
esac
