#!/usr/bin/env bash
# check-vendor-fresh.sh
#
# Verifies that vendor/upb/ and vendor/utf8_range/ are byte-identical
# to the protobuf upstream at the tag pinned in vendor/VERSION. Exits 0
# if they match, 1 if any file differs / is missing / has been added.
#
# Intended as a fast CI guard against hand-edited vendored files. Much
# cheaper than running update-vendor.sh + diffing — we only clone and
# diff, no build or test.
#
# Usage:
#     scripts/check-vendor-fresh.sh           # check pinned tag (vendor/VERSION)
#     scripts/check-vendor-fresh.sh v3.28.3   # check explicit tag (overrides VERSION)

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VENDOR="$ROOT/vendor"
VERSION_FILE="$VENDOR/VERSION"

UPSTREAM_REPO="https://github.com/protocolbuffers/protobuf.git"

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
    sed -n '2,15p' "$0"
    exit 0
fi

TAG="${1:-}"
if [[ -z "$TAG" ]]; then
    if [[ ! -f "$VERSION_FILE" ]]; then
        echo "error: $VERSION_FILE missing and no tag passed on the CLI" >&2
        exit 2
    fi
    # Structured key=value format (current); fall back to single-line
    # whole-file read for the historical format.
    TAG="$(awk -F= '/^tag=/ {print $2; exit}' "$VERSION_FILE")"
    if [[ -z "$TAG" ]]; then
        TAG="$(head -n 1 "$VERSION_FILE")"
    fi
fi

if [[ "${TAG:0:1}" != "v" ]]; then
    echo "error: tag must start with 'v' (got: $TAG)" >&2
    exit 2
fi

TMP_DIR="$(mktemp -d -t upb-vendor-check.XXXXXXXX)"
trap 'rm -rf "$TMP_DIR"' EXIT INT TERM

echo ">>> check-vendor-fresh: comparing local vendor/ against upstream @ $TAG"

if ! git clone --quiet --depth 1 --branch "$TAG" "$UPSTREAM_REPO" \
        "$TMP_DIR/protobuf" 2>/dev/null; then
    echo "error: failed to clone protobuf at tag '$TAG'" >&2
    exit 2
fi

UPSTREAM_SHA="$(git -C "$TMP_DIR/protobuf" rev-parse HEAD)"

# Cross-check the pinned SHA in VERSION_FILE (if present) against what
# the tag resolves to upstream now. Disagreement means either (a) the
# upstream tag was force-pushed since we vendored, or (b) someone hand-
# edited VERSION without re-running update-vendor.sh. Either way we
# want to know.
if [[ -f "$VERSION_FILE" ]]; then
    PINNED_SHA="$(awk -F= '/^sha=/ {print $2; exit}' "$VERSION_FILE")"
    if [[ -n "$PINNED_SHA" && "$PINNED_SHA" != "$UPSTREAM_SHA" ]]; then
        echo "DRIFT: SHA mismatch on tag $TAG" >&2
        echo "    pinned (vendor/VERSION): $PINNED_SHA" >&2
        echo "    upstream now resolves to: $UPSTREAM_SHA" >&2
        echo "    → upstream tag was likely force-pushed; re-run update-vendor.sh" >&2
        exit 1
    fi
fi

drift=0

# diff -r exit codes: 0 = identical, 1 = differs, 2 = error
# We tolerate exit 1 (drift) and only fail-hard on exit >=2.
check_tree() {
    local label="$1" local_path="$2" upstream_path="$3"
    if [[ ! -d "$local_path" ]]; then
        echo "DRIFT: $label missing locally ($local_path)" >&2
        drift=1
        return
    fi
    if [[ ! -d "$upstream_path" ]]; then
        echo "error: $label missing in upstream clone ($upstream_path)" >&2
        echo "       upstream layout may have changed at tag $TAG." >&2
        exit 2
    fi
    local diff_out
    set +e
    diff_out="$(diff -r --brief "$local_path" "$upstream_path" 2>&1)"
    local rc=$?
    set -e
    if [[ $rc -eq 0 ]]; then
        echo "OK: $label matches upstream"
    elif [[ $rc -eq 1 ]]; then
        echo "DRIFT: $label differs from upstream:" >&2
        printf '%s\n' "$diff_out" | sed 's/^/    /' >&2
        drift=1
    else
        echo "error: diff failed for $label (rc=$rc):" >&2
        printf '%s\n' "$diff_out" >&2
        exit 2
    fi
}

check_tree "vendor/upb"        "$VENDOR/upb"        "$TMP_DIR/protobuf/upb"
check_tree "vendor/utf8_range" "$VENDOR/utf8_range" "$TMP_DIR/protobuf/third_party/utf8_range"

if [[ $drift -eq 0 ]]; then
    echo
    echo "vendor/ is in sync with upstream @ $TAG"
    exit 0
else
    echo
    echo "vendor/ has drifted from upstream @ $TAG — see DRIFT lines above" >&2
    echo "to restore upstream:   ./scripts/update-vendor.sh $TAG" >&2
    exit 1
fi
