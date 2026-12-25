#!/bin/bash
# Updates VODscribe the way the app updates itself on Linux: the last release
# installed by the package manager, which fetches what the package asks for,
# then the new package by dpkg or rpm alone, which fetch nothing. A new package
# that asks for something the last release didn't is refused there, or left half
# installed, on the computer of everyone who updates in the app.
#
#   bash update-package.sh <last release's .deb or .rpm> <new one>
#
# Run as root in a fresh container of a distribution (e2e.yml's update job).
set -euo pipefail
old=$1 new=$2

case "$new" in
  *.deb)
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    # Without what it only recommends: a new package can't rely on that either.
    apt-get install -y -qq --no-install-recommends "$old" >/dev/null
    was=$(dpkg-query -W -f '${Version}' vodscribe)
    want=$(dpkg-deb -f "$new" Version)
    echo "installed: $was"
    # rpm refuses the same version or an older one, dpkg puts it there.
    if ! dpkg --compare-versions "$want" gt "$was"; then
      echo "$want is no update of $was" >&2
      exit 1
    fi
    dpkg -i "$new"
    now=$(dpkg-query -W -f '${Version}' vodscribe)
    changed=$(dpkg --verify vodscribe || true)
    ;;
  *.rpm)
    # As Fedora Workstation is installed: GStreamer's H.264 plugin over a stub
    # of the decoder, which Cisco's repository has.
    dnf install -y -q --disablerepo=fedora-cisco-openh264 noopenh264 gstreamer1-plugin-openh264 >/dev/null
    # Cisco's repository is left out without a word when it can't be reached,
    # and then "none of the providers can be installed": tried again. (The
    # update below isn't: it fetches nothing.)
    for wait in 20 60 0; do
      dnf install -y -q --setopt=install_weak_deps=False "$old" >/dev/null && break
      [ "$wait" != 0 ] || exit 1
      echo "the last release wasn't installed; tried again in $wait s" >&2
      sleep "$wait"
    done
    echo "installed: $(rpm -q vodscribe)"
    rpm -U "$new"
    want=$(rpm -qp --qf '%{VERSION}' "$new")
    now=$(rpm -q --qf '%{VERSION}' vodscribe)
    changed=$(rpm -V vodscribe || true)
    ;;
  *)
    echo "neither a .deb nor a .rpm: $new" >&2
    exit 2
    ;;
esac

# (Fails where one of the two programs isn't there.)
libraries=$(ldd /usr/bin/vodscribe /usr/bin/vodscribe-worker)
missing=$(grep "not found" <<<"$libraries" || true)
if [[ "$now" != "$want" || -n "$changed$missing" ]]; then
  echo "not updated to $want: $now is there" "$changed" "$missing" >&2
  exit 1
fi
echo "updated to $now"
