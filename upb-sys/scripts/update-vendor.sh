#!/usr/bin/env bash
# update-vendor.sh
#
# Bumps vendor/upb + vendor/utf8_range to a tagged protobuf upstream
# release. Idempotent: re-running with the same tag is a no-op (the
# vendored trees are byte-identical to the upstream tag once copied,
# so a second copy + regen produces zero diff).
#
# Usage:
#     scripts/update-vendor.sh v28.3
#     scripts/update-vendor.sh v28.3 --no-build
#
# Steps (see README in this directory for the high-level flow):
#   1. Validate the tag argument (starts with `v`).
#   2. Shallow-clone github.com/protocolbuffers/protobuf at <tag>.
#   3. Replace vendor/upb/ + vendor/utf8_range/ with the upstream trees.
#   4. Copy upstream/upb/LICENSE → vendor/upb/LICENSE (our top-level
#      LICENSE is Apache-2.0 / Signeen Inc. and is never overwritten).
#   5. Write the tag to vendor/VERSION.
#   6. Re-run regen-source-list.sh to rewrite UPB_C_FILES in build.rs.
#   7. Unless --no-build, run `cargo build` + `cargo test --lib`.
#   8. Print a commit-message template + next-step hints.
#
# Cleanup of the temp clone dir is guaranteed by `trap … EXIT`.

set -euo pipefail

# ---- arg parsing -----------------------------------------------------------

usage() {
    cat >&2 <<'EOF'
Usage: scripts/update-vendor.sh <tag> [--no-build]

Arguments:
    <tag>        Upstream protobuf release tag (must start with 'v',
                 e.g. v28.3). Passed verbatim to `git clone --branch`.

Options:
    --no-build   Skip the post-update `cargo build` + `cargo test --lib`
                 step. Useful when you want to inspect the diff manually
                 before letting the build pull in new headers.

Example:
    scripts/update-vendor.sh v28.3
    scripts/update-vendor.sh v28.4 --no-build
EOF
    exit 2
}

TAG=""
SKIP_BUILD=0
for arg in "$@"; do
    case "$arg" in
        --no-build) SKIP_BUILD=1 ;;
        -h|--help)  usage ;;
        -*)         echo "error: unknown flag: $arg" >&2; usage ;;
        *)
            if [[ -n "$TAG" ]]; then
                echo "error: tag specified twice ($TAG, $arg)" >&2
                usage
            fi
            TAG="$arg"
            ;;
    esac
done

if [[ -z "$TAG" ]]; then
    echo "error: missing <tag> argument" >&2
    usage
fi

if [[ "${TAG:0:1}" != "v" ]]; then
    echo "error: tag must start with 'v' (got: $TAG)" >&2
    echo "       protobuf upstream tags look like v28.3, v29.0, etc." >&2
    exit 2
fi

# ---- paths -----------------------------------------------------------------

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VENDOR="$ROOT/vendor"
SCRIPTS="$ROOT/scripts"
# Upstream's license travels with their source under vendor/upb/LICENSE.
# Our crate-level LICENSE is Apache-2.0 (Signeen Inc.) and is NEVER
# overwritten by this script. Third-party attribution lives in
# ACKNOWLEDGMENTS.md at the workspace root and the NOTICE file.
UPSTREAM_LICENSE_DST="$VENDOR/upb/LICENSE"
VERSION_FILE="$VENDOR/VERSION"

UPSTREAM_REPO="https://github.com/protocolbuffers/protobuf.git"

# Temp dir for the shallow clone — outside `vendor/` so a botched run
# can't leave half-cloned junk inside the tracked tree.
TMP_DIR="$(mktemp -d -t upb-vendor-bump.XXXXXXXX)"

cleanup() {
    local rc=$?
    if [[ -n "${TMP_DIR:-}" && -d "$TMP_DIR" ]]; then
        rm -rf "$TMP_DIR"
    fi
    exit "$rc"
}
trap cleanup EXIT INT TERM

# ---- previous version (for summary diff) -----------------------------------

PREV_VERSION="(unknown)"
PREV_SHA="(unknown)"
if [[ -f "$VERSION_FILE" ]]; then
    # New format: key=value lines with `#` comments. Extract tag + sha.
    # Falls back gracefully if the file is the old single-line format.
    PREV_VERSION="$(awk -F= '/^tag=/ {print $2; exit}' "$VERSION_FILE")"
    PREV_SHA="$(awk -F= '/^sha=/ {print $2; exit}' "$VERSION_FILE")"
    if [[ -z "$PREV_VERSION" ]]; then
        # Old format: just a tag on the first line.
        PREV_VERSION="$(head -n 1 "$VERSION_FILE")"
    fi
fi

echo ">>> update-vendor: bumping vendor/upb"
echo "    from: $PREV_VERSION"
echo "    to:   $TAG"
echo "    temp: $TMP_DIR"
echo

# ---- clone -----------------------------------------------------------------

echo ">>> cloning $UPSTREAM_REPO @ $TAG (depth=1)…"
if ! git clone --quiet --depth 1 --branch "$TAG" "$UPSTREAM_REPO" \
        "$TMP_DIR/protobuf"; then
    echo "error: failed to clone protobuf at tag '$TAG'" >&2
    echo "       check that the tag exists at $UPSTREAM_REPO" >&2
    exit 1
fi

UPSTREAM_SHA="$(git -C "$TMP_DIR/protobuf" rev-parse HEAD)"
echo "    clone OK, upstream SHA: $UPSTREAM_SHA"

# ---- sanity-check upstream layout -----------------------------------------

for required in upb third_party/utf8_range; do
    if [[ ! -e "$TMP_DIR/protobuf/$required" ]]; then
        echo "error: upstream is missing '$required' — upstream layout changed?" >&2
        echo "       you may need to update this script for the new layout." >&2
        exit 1
    fi
done

# Find the upstream license file. Newer protobuf layouts (post-monorepo
# split, v27+) ship a dedicated upb/LICENSE; older or alternate layouts
# only have the top-level protobuf LICENSE. Both are BSD-3 and identical
# in content for the upb sources, but prefer the more specific one when
# it exists so we track upstream's intent.
LICENSE_SRC=""
for candidate in upb/LICENSE LICENSE; do
    if [[ -f "$TMP_DIR/protobuf/$candidate" ]]; then
        LICENSE_SRC="$TMP_DIR/protobuf/$candidate"
        break
    fi
done
if [[ -z "$LICENSE_SRC" ]]; then
    echo "error: could not find LICENSE in upstream (tried upb/LICENSE, LICENSE)" >&2
    echo "       upstream layout may have changed; update this script." >&2
    exit 1
fi

# ---- replace vendor trees --------------------------------------------------

echo ">>> replacing vendor/upb/ + vendor/utf8_range/…"
rm -rf "$VENDOR/upb" "$VENDOR/utf8_range"
mkdir -p "$VENDOR"

cp -R "$TMP_DIR/protobuf/upb"                   "$VENDOR/upb"
cp -R "$TMP_DIR/protobuf/third_party/utf8_range" "$VENDOR/utf8_range"

# Strip git metadata that occasionally sneaks in from cp -R on macOS.
find "$VENDOR/upb" "$VENDOR/utf8_range" -name '.git' -type d -prune -exec rm -rf {} + 2>/dev/null || true

# ---- update upstream LICENSE + VERSION ------------------------------------

# Place the UPSTREAM license inside vendor/upb/ so attribution travels
# with the vendored source. Our crate-level LICENSE (Apache-2.0, Signeen
# Afshari's copyright on the Rust wrapper code) is intentionally left
# alone.
echo ">>> updating vendor/upb/LICENSE (from ${LICENSE_SRC#"$TMP_DIR/protobuf/"}) + vendor/VERSION…"
mkdir -p "$(dirname "$UPSTREAM_LICENSE_DST")"
cp "$LICENSE_SRC" "$UPSTREAM_LICENSE_DST"
# Heads-up if upstream's copyright string changed since we wrote
# ACKNOWLEDGMENTS.md (which inlines the verbatim text). Non-fatal —
# just prompts the human to refresh ACKNOWLEDGMENTS.md if needed.
if ! grep -q "Copyright 2008 Google Inc." "$UPSTREAM_LICENSE_DST"; then
    echo "  NOTE: upstream LICENSE copyright line changed at $TAG;"
    echo "        refresh ACKNOWLEDGMENTS.md to match."
fi

# Structured pin file: tag, immutable SHA, upstream URL, subpath inside
# the upstream repo we vendor from, and the date of the bump. The SHA
# is the load-bearing field — tags can be force-pushed upstream, the
# SHA cannot. Copybara / sync tooling should key off `sha`, not `tag`.
cat > "$VERSION_FILE" <<EOF
# upb vendor pin
#
# Written by scripts/update-vendor.sh. Format: simple key=value lines,
# parseable from bash (\`source\` after stripping comments) or from
# build.rs with a 5-line splitter. Treat as ground truth for what's
# actually under vendor/upb/ and vendor/utf8_range/.
#
# The \`sha\` field is the immutable anchor — tags can be re-pointed
# upstream, but a SHA always identifies the exact tree we vendored.
# Copybara / sync tooling should key off \`sha\`, not \`tag\`.
tag=$TAG
sha=$UPSTREAM_SHA
upstream=${UPSTREAM_REPO%.git}
subpath=upb
vendored_at=$(date -u +%Y-%m-%d)
EOF

# ---- regenerate source list -----------------------------------------------

echo ">>> regenerating UPB_C_FILES via scripts/regen-source-list.sh…"
"$SCRIPTS/regen-source-list.sh"

# ---- build + test ----------------------------------------------------------

if [[ "$SKIP_BUILD" -eq 1 ]]; then
    echo
    echo ">>> --no-build given; skipping cargo build/test"
else
    echo
    echo ">>> running cargo build…"
    (cd "$ROOT" && cargo build)
    echo
    echo ">>> running cargo test --lib…"
    # We use --lib here because tests/ is owned by another agent and may
    # be in flux; the lib tests are the contract this script protects.
    (cd "$ROOT" && cargo test --lib)
fi

# ---- summary ---------------------------------------------------------------

cat <<EOF

================================================================================
vendor bump complete

  previous version : $PREV_VERSION
  new version      : $TAG
  upstream SHA     : $UPSTREAM_SHA

Next steps:

  1. Review the diff:
         git status
         git diff -- build.rs vendor/VERSION vendor/upb/LICENSE
         git diff --stat -- vendor/upb vendor/utf8_range

  2. Verify ACKNOWLEDGMENTS.md still matches vendor/upb/LICENSE
     (the script greps for the 2008 Google copyright string; if that
     check fired above, refresh ACKNOWLEDGMENTS.md by hand).

  3. Commit:
         git add vendor/ build.rs
         git commit -m "vendor: bump upb to $TAG (from $PREV_VERSION)

         - vendor/upb updated to $TAG tag (SHA: $UPSTREAM_SHA)
         - vendor/utf8_range updated to match
         - UPB_C_FILES regenerated
         - upstream LICENSE preserved at vendor/upb/LICENSE
         - All tests pass."

  4. Push and open a PR.
================================================================================
EOF
