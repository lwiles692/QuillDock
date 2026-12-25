#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 3 ]]; then
    echo "Usage: $0 <tag> <owner/repo> <asset_file> [asset_file ...]" >&2
    exit 2
fi

TAG="$1"
REPO="$2"
shift 2
ASSETS=("$@")

export GH_TOKEN="${GH_TOKEN:-${GITHUB_TOKEN:-}}"
if [[ -z "${GH_TOKEN}" ]]; then
    echo "Error: GH_TOKEN or GITHUB_TOKEN is required to publish GitHub Release." >&2
    exit 1
fi

if ! command -v gh >/dev/null 2>&1; then
    echo "Error: GitHub CLI (gh) is not installed." >&2
    exit 1
fi

for asset in "${ASSETS[@]}"; do
    if [[ ! -f "$asset" ]]; then
        echo "Error: release asset not found: $asset" >&2
        exit 1
    fi
done

compute_sha256() {
    local file="$1"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$file" | awk '{print tolower($1)}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$file" | awk '{print tolower($1)}'
    else
        echo "Error: neither sha256sum nor shasum is available." >&2
        exit 1
    fi
}

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/quilldock-release.XXXXXX")"
trap 'rm -rf "$WORK_DIR"' EXIT

LOCAL_SUMS="$WORK_DIR/local-sums.txt"
: > "$LOCAL_SUMS"
for asset in "${ASSETS[@]}"; do
    base="$(basename "$asset")"
    hash="$(compute_sha256 "$asset")"
    printf '%s  %s\n' "$hash" "$base" >> "$LOCAL_SUMS"
done

echo "Prepared local checksums:"
cat "$LOCAL_SUMS"

# Best-effort fetch of annotated tag object so tag message can populate release notes.
if ! git rev-parse -q --verify "refs/tags/${TAG}" >/dev/null 2>&1; then
    git fetch origin "refs/tags/${TAG}:refs/tags/${TAG}" --no-tags --depth=1 >/dev/null 2>&1 || true
fi

NOTES_FILE="$WORK_DIR/release-notes.md"
if [[ "$(git cat-file -t "refs/tags/${TAG}" 2>/dev/null || true)" == "tag" ]]; then
    tag_notes="$(git for-each-ref --format='%(contents)' "refs/tags/${TAG}" | sed '/^[[:space:]]*$/{$d;}')"
    if [[ -n "${tag_notes}" ]]; then
        printf '%s\n' "${tag_notes}" > "$NOTES_FILE"
    fi
fi

# Create or update GitHub Release idempotently (safe under concurrent GHA + Codemagic runs).
upload_assets_to_existing_release() {
    gh release upload "${TAG}" "${ASSETS[@]}" --repo "${REPO}" --clobber
    if [[ -s "$NOTES_FILE" ]]; then
        gh release edit "${TAG}" --repo "${REPO}" --notes-file "$NOTES_FILE"
    fi
}

if gh release view "${TAG}" --repo "${REPO}" >/dev/null 2>&1; then
    echo "Release ${TAG} already exists; uploading assets with --clobber..."
    upload_assets_to_existing_release
else
    create_args=(
        --repo "${REPO}"
        --verify-tag
        --title "轻写 ${TAG}"
    )
    if [[ -s "$NOTES_FILE" ]]; then
        create_args+=(--notes-file "$NOTES_FILE")
    else
        create_args+=(--generate-notes)
    fi
    if [[ "${TAG}" == *-* ]]; then
        create_args+=(--prerelease)
    fi

    echo "Creating GitHub Release ${TAG}..."
    if ! gh release create "${TAG}" "${ASSETS[@]}" "${create_args[@]}"; then
        # Handle race where another CI workflow created the release concurrently.
        if gh release view "${TAG}" --repo "${REPO}" >/dev/null 2>&1; then
            echo "Release ${TAG} was created concurrently; uploading assets with --clobber..."
            upload_assets_to_existing_release
        else
            echo "Error: failed to create GitHub Release ${TAG}." >&2
            exit 1
        fi
    fi
fi

# Merge local checksums into remote SHA256SUMS.txt and verify against concurrent overwrites.
merge_checksums() {
    local remote_file="$1"
    local local_file="$2"
    local out_file="$3"

    awk '
        function trim(s) {
            sub(/\r$/, "", s)
            sub(/^[[:space:]]+/, "", s)
            sub(/[[:space:]]+$/, "", s)
            return s
        }
        FNR == NR {
            line = trim($0)
            if (line == "" || substr(line, 1, 1) == "#") next
            hash = tolower($1)
            if (length(hash) != 64 || hash !~ /^[0-9a-f]+$/) next
            name = line
            sub(/^[^[:space:]]+[[:space:]]+/, "", name)
            sub(/^\*/, "", name)
            sub(/^\.\//, "", name)
            if (name != "") local_names[name] = 1
            next
        }
        {
            line = trim($0)
            if (line == "" || substr(line, 1, 1) == "#") next
            hash = tolower($1)
            if (length(hash) != 64 || hash !~ /^[0-9a-f]+$/) next
            name = line
            sub(/^[^[:space:]]+[[:space:]]+/, "", name)
            sub(/^\*/, "", name)
            sub(/^\.\//, "", name)
            if (name != "" && !(name in local_names)) {
                printf "%s  %s\n", hash, name
            }
        }
    ' "$local_file" "$remote_file" > "$out_file.tmp"

    cat "$local_file" >> "$out_file.tmp"
    LC_ALL=C sort -k2,2 -u "$out_file.tmp" > "$out_file"
    rm -f "$out_file.tmp"
}

verify_local_entries_present() {
    local verify_file="$1"
    local local_file="$2"
    while IFS= read -r expected_line; do
        [[ -z "$expected_line" ]] && continue
        if ! grep -Fxq "$expected_line" "$verify_file"; then
            return 1
        fi
    done < "$local_file"
    return 0
}

VERIFY_SLEEP_SECONDS="${RELEASE_CHECKSUM_VERIFY_SLEEP:-4}"
MAX_ATTEMPTS="${RELEASE_CHECKSUM_MAX_ATTEMPTS:-4}"

for attempt in $(seq 1 "$MAX_ATTEMPTS"); do
    REMOTE_SUMS="$WORK_DIR/remote-sums-${attempt}.txt"
    MERGED_SUMS="$WORK_DIR/SHA256SUMS.txt"
    VERIFY_SUMS="$WORK_DIR/verify-sums-${attempt}.txt"
    : > "$REMOTE_SUMS"

    gh release download "${TAG}" \
        --repo "${REPO}" \
        --pattern "SHA256SUMS.txt" \
        --output "$REMOTE_SUMS" \
        --clobber >/dev/null 2>&1 || true

    merge_checksums "$REMOTE_SUMS" "$LOCAL_SUMS" "$MERGED_SUMS"

    echo "Uploading merged SHA256SUMS.txt (attempt ${attempt}/${MAX_ATTEMPTS}):"
    cat "$MERGED_SUMS"
    gh release upload "${TAG}" "$MERGED_SUMS" --repo "${REPO}" --clobber

    if [[ "${VERIFY_SLEEP_SECONDS}" -gt 0 ]]; then
        sleep "${VERIFY_SLEEP_SECONDS}"
    fi

    rm -f "$VERIFY_SUMS"
    if gh release download "${TAG}" \
        --repo "${REPO}" \
        --pattern "SHA256SUMS.txt" \
        --output "$VERIFY_SUMS" \
        --clobber; then
        if verify_local_entries_present "$VERIFY_SUMS" "$LOCAL_SUMS"; then
            echo "Verified SHA256SUMS.txt contains all local release assets."
            exit 0
        fi
        echo "Detected concurrent SHA256SUMS.txt update; re-merging..." >&2
    else
        echo "Warning: failed to download SHA256SUMS.txt for verification (attempt ${attempt}/${MAX_ATTEMPTS})." >&2
    fi
done

echo "Error: failed to verify SHA256SUMS.txt after ${MAX_ATTEMPTS} attempts." >&2
exit 1
