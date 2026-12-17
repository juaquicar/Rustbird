#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p target
c++ -std=c++17 -fPIC -Wall -Wextra tests/desktop.cpp ui/desktop.cpp \
    $(pkg-config --cflags --libs Qt5PrintSupport Qt5Network Qt5DBus) -o target/test-desktop
config=$(mktemp -d)
trap 'rm -rf "$config"' EXIT
XDG_CONFIG_HOME="$config" QT_QPA_PLATFORM=offscreen timeout 20 target/test-desktop
