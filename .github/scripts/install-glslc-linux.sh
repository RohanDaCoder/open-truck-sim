#!/usr/bin/env bash
# Install glslc for a Linux CI job. Ubuntu 24.04 has no glslc package, so the
# shaderc pair is taken from Debian (self-contained apart from libshaderc.so.1).
# wts-render's build.rs finds the compiler through $GLSLC.
set -euo pipefail

version=2025.2-1
prefix="${1:-$RUNNER_TEMP/glslc}"

mkdir -p "$prefix"
for pkg in glslc libshaderc1; do
  curl -fsSL -o "$pkg.deb" "http://deb.debian.org/debian/pool/main/s/shaderc/${pkg}_${version}_amd64.deb"
  dpkg -x "$pkg.deb" "$prefix"
done

glslc="$prefix/usr/bin/glslc"
libdir="$prefix/usr/lib/x86_64-linux-gnu"
LD_LIBRARY_PATH="$libdir" "$glslc" --version

{
  echo "GLSLC=$glslc"
  echo "LD_LIBRARY_PATH=${LD_LIBRARY_PATH:+$LD_LIBRARY_PATH:}$libdir"
} >> "$GITHUB_ENV"
