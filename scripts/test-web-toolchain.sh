#!/usr/bin/env bash
# Exercise platform selection without network access or changing the user's toolchain.
set -euo pipefail
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export ERPFORALL_TOOLCHAIN="$work/tools" PATH="$work:$PATH"
cat > "$work/uname" <<'SH'
#!/bin/sh
case "$1" in -s) echo "$OS";; -m) echo "$ARCH";; *) exit 1;; esac
SH
cat > "$work/curl" <<'SH'
#!/bin/sh
while [ "$1" != -o ]; do shift; done
printf '%s\n' "$3" > "$ERPFORALL_TOOLCHAIN/request"
printf 'invalid archive' > "$2"
SH
chmod +x "$work/uname" "$work/curl"
for pair in Linux/aarch64:linux-arm64 Linux/arm64:linux-arm64 Linux/x86_64:linux-x64 Darwin/arm64:darwin-arm64 Linux/other:unsupported; do
  host=${pair%:*}
  export OS=${host%/*} ARCH=${host#*/}
  rm -f "$ERPFORALL_TOOLCHAIN/request"
  if ./web-toolchain.sh install > "$work/log" 2>&1; then exit 1; fi
  if [ "${pair#*:}" = unsupported ]; then
    grep -q 'unsupported platform' "$work/log"
    test ! -e "$ERPFORALL_TOOLCHAIN/request"
  else
    grep -q 'SHA-256 mismatch' "$work/log"
    grep -Fq -- "-${pair#*:}.tar.gz" "$ERPFORALL_TOOLCHAIN/request"
  fi
done
