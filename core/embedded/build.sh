#!/bin/bash
set -euo pipefail
umask 077
cd "$(dirname "$0")"
OSS=$(cd ../.. && pwd)
export GOTOOLCHAIN=local
mkdir -p build
if ! [ -x build/protoc-gen-go ]; then
  go build -mod=mod -o build/protoc-gen-go google.golang.org/protobuf/cmd/protoc-gen-go
fi
export PATH="$PWD/build:$PATH"
protoc_bin=${PROTOC:-$(command -v protoc || true)}
if [[ -z "$protoc_bin" ]]; then
  protoc_bin=$(find ~/.cargo/registry/src -path '*/protoc-bin-vendored-macos-aarch_64-*/bin/protoc' -print | sort | tail -1)
fi
[[ -x "$protoc_bin" ]] || { echo "Set PROTOC to the path of protoc." >&2; exit 1; }
files=("$OSS"/proto/supertag/runtime/v2/*.proto)
opts=()
for f in "${files[@]}"; do
 opts+=("--go_opt=Msupertag/runtime/v2/$(basename "$f")=supertag.local/embedded/wire")
done
"$protoc_bin" -I"$OSS/proto" --go_out=. --go_opt=module=supertag.local/embedded "${opts[@]}" "${files[@]}"
case "${1:-ios}" in
  test) go test ./...; exit ;;
  desktop) go build -p 3 -buildmode=c-shared -o "build/EmbeddedHost.$(if [[ $(go env GOOS) = darwin ]]; then echo dylib; else echo so; fi)" .; exit ;;
  ios) export GOOS=ios GOARCH=arm64 CGO_ENABLED=1 CC="$PWD/build/clang-ios"
    sed 's/^SDK=iphonesimulator/SDK=iphoneos/;s/^PLATFORM=ios-simulator/PLATFORM=ios/' "$(go env GOROOT)/misc/ios/clangwrap.sh" > "$CC"
    chmod 700 "$CC";;
  *) echo "Usage: bash build.sh [ios|desktop|test]" >&2; exit 2;;
esac
go build -p 3 -buildmode=c-archive -o build/EmbeddedHost.a .
