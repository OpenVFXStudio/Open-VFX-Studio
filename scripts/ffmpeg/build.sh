#!/bin/bash
# Builds the libraries and then ffmpeg out of unpacked, checked sources. Started by build.mjs, which sets:
#   PLATFORM  win32-x64, darwin-arm64, linux-x64, linux-arm64     RECIPE  this folder
#   SRC       folder with one folder per part (fresh copies)      OUT     where everything is installed
#   JOBS      how many at once                                    FLAGS   file with ffmpeg's options, one per line
#   ONLY      only these steps, with commas (for finding a fault)
#   KEEP      1: leave out the steps a stopped build had finished, and go on past a broken library to see them all
# It fetches nothing. On Windows it runs in Git's bash with Visual Studio's variables already set.
set -euo pipefail
say() { printf '\n== %s\n' "$*"; }

export OVS_PC_DIR="$OUT/pc" OVS_PC_PREFIX="$OUT"
mkdir -p "$OUT/bin" "$OUT/lib" "$OUT/include" "$OVS_PC_DIR" "$OUT/tools"
case $PLATFORM in win32-*) win=1 ;; *) win= ;; esac

# Each step runs in a bash of its own, so that `set -e` holds inside it.
if [ $# = 0 ]; then
  steps=(zlib freetype harfbuzz dav1d vpx headers)
  [ -z "$win" ] || steps=(tools "${steps[@]}")
  broken=()
  for step in "${steps[@]}" configure ffmpeg; do
    if [ "${KEEP:-}" = 1 ] && [ -f "$OUT/done-$step" ]; then echo "== $step: done before"; continue; fi
    if [ -n "${ONLY:-}" ] && [[ ",$ONLY," != *",$step,"* ]]; then continue; fi
    case $step in configure|ffmpeg) [ ${#broken[@]} = 0 ] || break ;; esac
    say "$step"
    if "$BASH" "$0" "$step"; then touch "$OUT/done-$step"
    elif [ "${KEEP:-}" = 1 ]; then echo "== $step: BROKEN"; broken+=("$step")
    else exit 1; fi
  done
  [ ${#broken[@]} = 0 ] || { echo "broken: ${broken[*]}"; exit 1; }
  exit 0
fi

if [ -n "$win" ]; then
  # MSVC's link.exe has to come before Git's program of the same name.
  export PATH="$(dirname "$(command -v cl)"):$(cygpath -u "$OUT")/tools:/usr/bin:/mingw64/bin:$PATH"
  export CC=cl CXX=cl
  export OVS_SH="$(cygpath -m /usr/bin/sh.exe)"
  make() { command make SHELL="$OUT/tools/sh/sh.exe" .SHELLFLAGS=--ovs "$@"; } # see sh.c
fi

pc() { printf 'Version: %s\nCflags: %s\nLibs: %s\n' "$2" "$3" "$4" >"$OVS_PC_DIR/$1.pc"; }
version() { cat "$SRC/$1/.ovs-version"; }
cm() { # name, source folder, options…
  local name=$1 from=$2; shift 2
  cmake -G Ninja -S "$from" -B "$SRC/build-$name" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$OUT" -DCMAKE_INSTALL_LIBDIR=lib \
    -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded -DCMAKE_POSITION_INDEPENDENT_CODE=ON "$@"
  cmake --build "$SRC/build-$name" -j "$JOBS"
  cmake --install "$SRC/build-$name"
}

build_tools() {
  cp "$SRC/nasm/nasm.exe" "$OUT/tools/"
  # With its folder: cmd may be told not to look for programs in the current one.
  (cd "$SRC/make" && cmd //c ".\\build_w32.bat --without-guile")
  cp "$SRC/make/WinRel/gnumake.exe" "$OUT/tools/make.exe"
  mkdir -p "$OUT/tools/sh"
  (cd "$OUT/tools/sh" && cl -nologo -O2 -W3 "$(cygpath -w "$RECIPE/sh.c")" -Fe:sh.exe shell32.lib)
  # Does a long command arrive whole? With Git's sh alone it does not, and nothing says so.
  words=$(seq -f 'word%05g' 1 2800)
  printf 'all:\n\t@set -- "one" %s; echo $$#\n' "$(echo $words)" >"$OUT/tools/long.mk"
  [ "$(make -f "$OUT/tools/long.mk")" = 2801 ] || { echo "a long command does not arrive whole"; exit 1; }
  # The same for backslashes and quotes, which ffmpeg's own commands need.
  printf '%s\n\t%s\n' 'all:' "@printf '%s' 'a\\\\b \"c\" \\\"d\\\"'" >"$OUT/tools/quotes.mk"
  [ "$(make -f "$OUT/tools/quotes.mk")" = 'a\\b "c" \"d\"' ] || { echo "a command with backslashes arrives changed"; exit 1; }
}

build_zlib() {
  cm zlib "$SRC/zlib" -DZLIB_BUILD_SHARED=OFF -DZLIB_BUILD_TESTING=OFF
  if [ -n "$win" ]; then cp "$(ls "$OUT"/lib/*z*.lib | head -1)" "$OUT/lib/zlib.lib.tmp" && mv "$OUT/lib/zlib.lib.tmp" "$OUT/lib/zlib.lib"; fi
  pc zlib "$(version zlib)" '-I${prefix}/include' '-L${prefix}/lib -lz'
}

build_freetype() {
  cm freetype "$SRC/freetype" -DBUILD_SHARED_LIBS=OFF -DFT_DISABLE_ZLIB=ON -DFT_DISABLE_BZIP2=ON -DFT_DISABLE_PNG=ON -DFT_DISABLE_HARFBUZZ=ON \
    -DFT_DISABLE_BROTLI=ON -DFT_DISABLE_HVF=ON
  # pkg-config counts FreeType's interface apart from its release; the installed file knows the number.
  pc freetype2 "$(sed -n 's/^Version: *//p' "$OUT/lib/pkgconfig/freetype2.pc")" '-I${prefix}/include/freetype2' '-L${prefix}/lib -lfreetype'
}

build_harfbuzz() {
  cxx=; case $PLATFORM in darwin-*) cxx=' -lc++' ;; linux-*) cxx=' -lstdc++ -lm' ;; esac
  cm harfbuzz "$RECIPE/cmake/harfbuzz" -DHARFBUZZ="$SRC/harfbuzz" -DFREETYPE_INCLUDE="$OUT/include/freetype2"
  pc harfbuzz "$(version harfbuzz)" '-I${prefix}/include/harfbuzz -I${prefix}/include/freetype2' "-L\${prefix}/lib -lharfbuzz -lfreetype$cxx"
}

build_dav1d() {
  cm dav1d "$RECIPE/cmake/dav1d" -DDAV1D="$SRC/dav1d" -DDAV1D_VERSION="$(version dav1d)" ${win:+-DCMAKE_ASM_NASM_COMPILER="$OUT/tools/nasm.exe"}
  pc dav1d "$(version dav1d)" '-I${prefix}/include' '-L${prefix}/lib -ldav1d'
}

build_vpx() {
  case $PLATFORM in
    win32-x64) t=x86_64-win64-vs${VisualStudioVersion%%.*} ;; # 17: Visual Studio 2022, 18: 2026
    darwin-arm64) t=arm64-darwin24-gcc ;;
    linux-x64) t=x86_64-linux-gcc ;;
    linux-arm64) t=arm64-linux-gcc ;;
  esac
  (
    # Beside its source and called by a relative path: our make for Windows does not know /c/… names.
    mkdir -p "$SRC/build-vpx" && cd "$SRC/build-vpx"
    unset CC CXX # for Windows it writes Visual Studio projects and finds the compiler itself
    ../libvpx/configure --target=$t --prefix="$OUT" --disable-examples --disable-tools --disable-docs --disable-unit-tests --enable-pic \
      --enable-vp9-highbitdepth --enable-runtime-cpu-detect ${win:+--enable-static-msvcrt --as=nasm}
    make -j "$JOBS"
    make install
  )
  if [ -n "$win" ]; then cp "$(find "$OUT/lib" "$SRC/build-vpx" -name vpxmt.lib | head -1)" "$OUT/lib/vpx.lib"; fi
  pc vpx "$(version libvpx)" '-I${prefix}/include' '-L${prefix}/lib -lvpx'
}

build_headers() {
  if [ -d "$SRC/nv-codec-headers" ]; then
    cp -r "$SRC/nv-codec-headers/include/ffnvcodec" "$OUT/include/"
    pc ffnvcodec "$(sed -n 's/^Version: *//p' "$SRC/nv-codec-headers/ffnvcodec.pc.in")" '-I${prefix}/include' ''
  fi
  if [ -d "$SRC/amf-headers" ]; then cp -r "$SRC/amf-headers/AMF" "$OUT/include/"; fi
}

# ffmpeg prints its options with `-version`, so no folder of the building machine may be among them: headers and
# libraries are named by variables instead, for configure and for make alike.
use_libraries() {
  unset CC CXX
  if [ -n "$win" ]; then export INCLUDE="$(cygpath -w "$OUT/include");$INCLUDE" LIB="$(cygpath -w "$OUT/lib");$LIB"
  else export CPATH="$OUT/include" LIBRARY_PATH="$OUT/lib"; fi
  case $PLATFORM in darwin-*) export MACOSX_DEPLOYMENT_TARGET=12.0 ;; esac
}

build_configure() {
  flags=()
  while IFS= read -r f; do f=${f%$'\r'}; [ -z "$f" ] || flags+=("$f"); done <"$FLAGS"
  cd "$SRC/ffmpeg"
  tr -d '\r' <"$RECIPE/pkg-config.sh" >ovs-pkg-config.sh
  chmod +x ovs-pkg-config.sh
  # A relative prefix, for the same reason.
  common=(--prefix=ovs-out --pkg-config=./ovs-pkg-config.sh)
  if [ -n "$win" ]; then
    cp "$RECIPE/msvc-math.h" "$OUT/include/ovs-msvc-math.h"
    # The C runtime: Microsoft's own part (vcruntime) goes in, Windows' part (ucrt) is used from Windows, one for all DLLs.
    # dxguid.lib: numbers of Direct3D 11 that scale_d3d11 names and ffmpeg does not ask the Windows SDK for.
    common+=(--toolchain=msvc --enable-shared --disable-static "--extra-cflags=-MT -Brepro -FIovs-msvc-math.h"
      "--extra-ldflags=-Brepro -nodefaultlib:libucrt.lib -defaultlib:ucrt.lib -defaultlib:dxguid.lib")
  else
    common+=(--enable-pic --disable-shared --enable-static)
    case $PLATFORM in darwin-*) common+=(--cc=clang) ;; esac
  fi
  use_libraries
  ./configure "${common[@]}" "${flags[@]}" || { tail -40 ffbuild/config.log; exit 1; }
}

build_ffmpeg() {
  cd "$SRC/ffmpeg"
  use_libraries
  make -j "$JOBS"
  make install
  rm -rf "$OUT/ffmpeg"
  mv ovs-out "$OUT/ffmpeg"
}

"build_$1"
