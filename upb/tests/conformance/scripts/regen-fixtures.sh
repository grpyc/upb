#!/usr/bin/env bash
# Regenerate tests/conformance/fixtures/*.fds from tests/conformance/protos/*.proto.
#
# Idempotent; safe to re-run. Requires `protoc` on $PATH (any 3.x release works;
# the committed blobs were last regenerated with libprotoc 3.21.12).
#
# `--include_imports` bakes the transitive Well-Known Type descriptors
# (google.protobuf.{Any,Timestamp,Duration,...}) into each test-message .fds
# so the runtime DefPool can resolve every type from a single
# `add_serialized_set` call — no filesystem lookups required.

set -euo pipefail

if ! command -v protoc >/dev/null 2>&1; then
    echo "error: protoc not found on PATH" >&2
    echo "       install it (apt: 'protobuf-compiler', brew: 'protobuf') and retry" >&2
    exit 1
fi

# Resolve the conformance/ root from this script's location so the
# user can invoke us from any CWD.
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "${HERE}/.." && pwd)"   # tests/conformance/
PROTOS="${ROOT}/protos"
FIXTURES="${ROOT}/fixtures"

mkdir -p "${FIXTURES}"

# The conformance.proto file has no external imports; only the
# local-include path is needed.
echo "[regen] conformance.fds"
protoc \
    --include_imports \
    -I="${PROTOS}" \
    --descriptor_set_out="${FIXTURES}/conformance.fds" \
    "${PROTOS}/conformance.proto"

# test_messages_proto{2,3}.proto import google/protobuf/{any,duration,struct,
# timestamp,field_mask,wrappers}.proto. On Debian/Ubuntu the
# `protobuf-compiler` package installs the WKT .proto files under
# /usr/include; macOS Homebrew puts them under
# `$(brew --prefix protobuf)/include`. We try a few common locations and
# error out clearly if none match — easier than silently producing a
# truncated .fds.
WKT_INCLUDE=""
for candidate in /usr/include /usr/local/include "$(brew --prefix protobuf 2>/dev/null)/include"; do
    if [[ -f "${candidate}/google/protobuf/any.proto" ]]; then
        WKT_INCLUDE="${candidate}"
        break
    fi
done

if [[ -z "${WKT_INCLUDE}" ]]; then
    echo "error: cannot find google/protobuf/any.proto in /usr/include," \
         "/usr/local/include, or brew --prefix protobuf/include" >&2
    echo "       install the protobuf WKT .proto files and retry" >&2
    exit 1
fi

for proto in test_messages_proto2 test_messages_proto3; do
    echo "[regen] ${proto}.fds"
    protoc \
        --include_imports \
        -I="${PROTOS}" \
        -I="${WKT_INCLUDE}" \
        --descriptor_set_out="${FIXTURES}/${proto}.fds" \
        "${PROTOS}/${proto}.proto"
done

echo
echo "Regenerated:"
ls -la "${FIXTURES}"/*.fds
