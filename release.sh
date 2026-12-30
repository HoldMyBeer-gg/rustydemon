#!/usr/bin/env bash
# release.sh: bump the workspace version and publish all crates in dependency order.
#
# Usage:
#   ./release.sh 0.2.0          # bump to 0.2.0, publish everything
#   ./release.sh 0.2.0 --dry-run  # bump only, skip cargo publish
#
# Crates are published in dependency order so crates.io never sees a crate
# that references an as-yet-unpublished dependency.
#
# Publish order (each after what it depends on):
#   rustydemon-blp2, rustydemon-gr2, rustydemon-mpk, rustydemon-mdx, rustydemon-messiah
#   (needs mpk), rustydemon-frostbite, rustydemon-myp, rustydemon-gawb, rustydemon-oodle,
#   rustydemon-unreal (needs oodle), rustydemon-lib (needs mpk, messiah and frostbite)
#
# The GUI (rustydemon) and CLI (rustydemon-cli) ship as release binaries, not
# through crates.io.

set -euo pipefail

# ── Arguments ─────────────────────────────────────────────────────────────────
NEW_VERSION="${1:?Usage: ./release.sh <version> [--dry-run]}"
DRY_RUN=false
[[ "${2-}" == "--dry-run" ]] && DRY_RUN=true

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

# ── Helpers ───────────────────────────────────────────────────────────────────
info()  { echo "[release] $*"; }
die()   { echo "[release] ERROR: $*" >&2; exit 1; }

publish() {
    local crate="$1"
    if [[ "$DRY_RUN" == true ]]; then
        info "DRY RUN: would publish $crate"
    else
        info "Publishing $crate …"
        cargo publish -p "$crate"
        # crates.io needs a moment to index the new version before dependents can use it.
        info "Waiting 20 s for crates.io to index $crate …"
        sleep 20
    fi
}

# ── Validate version format ───────────────────────────────────────────────────
if ! [[ "$NEW_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    die "Version must be in MAJOR.MINOR.PATCH format (got: $NEW_VERSION)"
fi

# ── Check working tree is clean ───────────────────────────────────────────────
if [[ -n "$(git status --porcelain --untracked-files=no)" ]]; then
    die "Working tree is not clean. Commit or stash changes before releasing."
fi

# ── Bump version in workspace Cargo.toml ──────────────────────────────────────
OLD_VERSION="$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\(.*\)"/\1/p' Cargo.toml | head -1)"
info "Bumping workspace version $OLD_VERSION to $NEW_VERSION …"
sed -i.bak "s/^version[[:space:]]*=[[:space:]]*\".*\"/version     = \"$NEW_VERSION\"/" Cargo.toml
rm -f Cargo.toml.bak

# Path dependencies between workspace crates pin a version too, because
# crates.io needs one; move those pins along with the workspace.
for manifest in */Cargo.toml; do
    sed -i.bak -E "/^rustydemon-[a-z0-9-]+[[:space:]]*=/ s/version[[:space:]]*=[[:space:]]*\"$OLD_VERSION\"/version = \"$NEW_VERSION\"/" "$manifest"
    rm -f "$manifest.bak"
done

# ── Verify everything still builds and tests pass ─────────────────────────────
info "Running full test suite …"
cargo test --workspace

# ── Commit and tag ────────────────────────────────────────────────────────────
info "Committing version bump …"
git add Cargo.toml Cargo.lock ./*/Cargo.toml
git commit -m "Release v${NEW_VERSION}"
git tag "v${NEW_VERSION}"

# ── Publish ───────────────────────────────────────────────────────────────────
publish rustydemon-blp2
publish rustydemon-gr2
publish rustydemon-mpk
publish rustydemon-mdx
publish rustydemon-messiah
publish rustydemon-frostbite
publish rustydemon-myp
publish rustydemon-gawb
publish rustydemon-oodle
publish rustydemon-unreal
publish rustydemon-lib

info "Done. Push the commit and tag with:"
info "  git push && git push origin v${NEW_VERSION}"
