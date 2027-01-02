#!/usr/bin/env bash
set -euo pipefail

LIBRAW_VERSION="${LIBRAW_VERSION:-0.22.3}"
LIBRAW_COMMIT="${LIBRAW_COMMIT:-cf02d66eb5c19d4e46df7aee0582e47a4918509a}"
LIBRAW_AUDIT_BIN="${LIBRAW_AUDIT_BIN:-./build/libraw-camera-audit}"

RUN_DIR="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/newday-libraw-camera-audit"
FIXTURE_DIR="$RUN_DIR/fixtures"
REPORT="$RUN_DIR/LIBRAW-CAMERA-METADATA-AUDIT.txt"
mkdir -p "$FIXTURE_DIR"
rm -f "$REPORT"

BASE_URL="https://github.com/tellodaniel/revelraw-sample-raw-files/releases/download/v1"

# The same exact release assets and SHA-256 values used by the NewDay Rawler
# fixture audit. The upstream sample repository states CC0 1.0; verify the
# photographer declaration before any redistribution. Nothing is committed.
declare -a FILES=(
  "Canon-EOS-R.CR3|cfd118af4477ef37538eb953421572a7a5c80694e59764049223107cc0c9ae83"
  "Canon-5D-Mark-IV.CR2|02b23f9cc6dc4c99fb39aa4d1f65ac227804d06461ac1bd0f842aa2f3beb8fe4"
  "Canon-EOS-D60.CRW|2b98659ecff170af1dfe44f89b493139e75e995b2979686f6ff0847cfb56b97f"
  "Nikon-Z6III.NEF|17180e80555c149c5954a8a2f09459ede593b49731f1941f7094be105f3520e2"
  "Sony-a7III.ARW|250784580ea527442c09004417bb0eead484f2bf3ee8f9121a776ac65bb50d0f"
)

declare -a INPUTS=()
MANIFEST="$RUN_DIR/SHA256SUMS.csv"
printf 'file,sha256,source,license_note\n' > "$MANIFEST"

for item in "${FILES[@]}"; do
  file="${item%%|*}"
  expected="${item##*|}"
  path="$FIXTURE_DIR/$file"
  url="$BASE_URL/$file"
  curl --fail --location --retry 5 --retry-all-errors --retry-delay 3 \
    --connect-timeout 30 --max-time 300 --user-agent "NewDay-LibRaw-audit" \
    "$url" --output "$path"
  printf '%s  %s\n' "$expected" "$path" | sha256sum --check --status
  actual="$(sha256sum "$path" | cut -d ' ' -f1)"
  printf '"%s","%s","%s","%s"\n' \
    "$file" "$actual" "$url" \
    "CC0 1.0 claimed upstream; confirm source terms before redistribution" >> "$MANIFEST"
  INPUTS+=("$path")
done

{
  echo "NewDay LibRaw native camera metadata comparison"
  echo "LibRaw version: $LIBRAW_VERSION"
  echo "LibRaw source commit: $LIBRAW_COMMIT"
  echo "Comparison scope: file decode and metadata only; no dcraw_process, demosaic, color conversion, or image rendering."
  echo "Fixture source: tellodaniel/revelraw-sample-raw-files release v1"
  echo "Fixture validation: all files passed SHA-256 verification before decoding."
  echo "Fixture license note: upstream claims CC0 1.0; verify photographer declarations before redistribution."
  echo "LibRaw licensing: dual-licensed LGPL-2.1 or CDDL-1.0; this is a CI-only diagnostic build, not a NewDay runtime dependency."
  echo "Field interpretation must follow the pinned LibRaw 0.22.3 API documentation."
  echo
} > "$REPORT"

set +e
"$LIBRAW_AUDIT_BIN" "${INPUTS[@]}" > "$RUN_DIR/libraw-output.txt" 2>&1
audit_status=$?
set -e
cat "$RUN_DIR/libraw-output.txt" >> "$REPORT"
printf '\nLIBRAW_AUDIT_EXIT_CODE=%s\n' "$audit_status" >> "$REPORT"
printf '\nFixture manifest: %s\n' "$MANIFEST"
printf 'Audit report: %s\n' "$REPORT"
exit "$audit_status"
