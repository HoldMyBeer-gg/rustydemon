#!/usr/bin/env bash
# Checks that a Linux build of the app can play sound.
#
#   scripts/check-linux-sound.sh PATH_TO_BINARY
#
# Sound on Linux is behind the `audio` feature, and a build without it works
# in every other way, so a release once shipped silent with nothing failing.
# A build with sound needs the ALSA library; one without never mentions it.
set -euo pipefail

binary="${1:?usage: check-linux-sound.sh PATH_TO_BINARY}"
[ -f "$binary" ] || { echo "check-linux-sound: no file at $binary" >&2; exit 1; }

needed="$(readelf -d "$binary" | grep NEEDED || true)"
if ! grep -qF '[libasound.so.2]' <<<"$needed"; then
  echo "check-linux-sound: $binary was built without sound (--features audio)" >&2
  exit 1
fi
echo "check-linux-sound: $binary plays sound through ALSA"
