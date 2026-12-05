#!/bin/bash
# Uploads a packed dist image (package-dist.sh) to Cloudflare R2 through its S3-compatible API:
#   s3://$R2_BUCKET/os/<version>/{os-<version>.img.xz, SHA256SUMS, SHA256SUMS.minisig}
# Usage: upload-r2.sh OUTDIR VERSION
# Credentials come from the environment only (the release workflow maps the repository secrets
# R2_ACCESS_KEY_ID, R2_SECRET_ACCESS_KEY, R2_ACCOUNT_ID and R2_BUCKET to these names). Nothing is
# written to a config file and nothing secret is printed.
# Needs rclone (preferred: one static binary, `pacman -S rclone`) or aws-cli v2.
# The image goes up first and the checksums last, so a reader never sees SHA256SUMS for an image that
# is not there yet. An object that exists with the same size and checksum is not sent again.
set -euo pipefail
set +x
OUTDIR=${1:?output folder}
VERSION=${2:?version}
case $VERSION in *[!0-9A-Za-z.-]*|'') echo "bad version: $VERSION" >&2; exit 2 ;; esac
for v in R2_ACCESS_KEY_ID R2_SECRET_ACCESS_KEY R2_ACCOUNT_ID R2_BUCKET; do
  [ -n "${!v:-}" ] || { echo "upload-r2: $v is not set" >&2; exit 1; }
done
case $R2_ACCOUNT_ID in *[!0-9a-f]*) echo "upload-r2: R2_ACCOUNT_ID is not an account id" >&2; exit 1 ;; esac
case $R2_BUCKET in *[!a-z0-9-]*) echo "upload-r2: R2_BUCKET is not a bucket name" >&2; exit 1 ;; esac

NAME=os-$VERSION.img.xz
FILES=("$NAME" SHA256SUMS SHA256SUMS.minisig)
for f in "${FILES[@]}"; do
  [ -s "$OUTDIR/$f" ] || { echo "upload-r2: missing $OUTDIR/$f" >&2; exit 1; }
done
# The checksum file must name the image it travels with.
grep -q "  $NAME\$" "$OUTDIR/SHA256SUMS" || { echo "upload-r2: SHA256SUMS does not list $NAME" >&2; exit 1; }

ENDPOINT=https://$R2_ACCOUNT_ID.r2.cloudflarestorage.com
DEST=os/$VERSION

if command -v rclone > /dev/null; then
  # An rclone remote defined by environment variables only (no rclone.conf).
  export RCLONE_CONFIG_R2_TYPE=s3 RCLONE_CONFIG_R2_PROVIDER=Cloudflare RCLONE_CONFIG_R2_ENDPOINT=$ENDPOINT
  export RCLONE_CONFIG_R2_ACCESS_KEY_ID=$R2_ACCESS_KEY_ID RCLONE_CONFIG_R2_SECRET_ACCESS_KEY=$R2_SECRET_ACCESS_KEY
  export RCLONE_CONFIG_R2_REGION=auto RCLONE_CONFIG_R2_NO_CHECK_BUCKET=true
  for f in "${FILES[@]}"; do
    rclone copyto --checksum --s3-upload-concurrency 8 --s3-chunk-size 64M "$OUTDIR/$f" "r2:$R2_BUCKET/$DEST/$f"
    echo "uploaded $DEST/$f"
  done
  rclone lsl "r2:$R2_BUCKET/$DEST/"
elif command -v aws > /dev/null; then
  export AWS_ACCESS_KEY_ID=$R2_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY=$R2_SECRET_ACCESS_KEY AWS_DEFAULT_REGION=auto
  # R2 does not take the newer default integrity headers of aws-cli 2.23+.
  export AWS_REQUEST_CHECKSUM_CALCULATION=when_required AWS_RESPONSE_CHECKSUM_VALIDATION=when_required
  for f in "${FILES[@]}"; do
    aws s3 cp --only-show-errors --endpoint-url "$ENDPOINT" "$OUTDIR/$f" "s3://$R2_BUCKET/$DEST/$f"
    echo "uploaded $DEST/$f"
  done
  aws s3 ls --endpoint-url "$ENDPOINT" "s3://$R2_BUCKET/$DEST/"
else
  echo "upload-r2: needs rclone or aws-cli" >&2
  exit 1
fi
