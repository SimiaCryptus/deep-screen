#!/usr/bin/env bash
set -euo pipefail

INFRA=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-recurse) shift ;;
    --infra) INFRA=1; shift ;;
    -h|--help)
      echo "Usage: ./deploy.sh [--infra] [--no-recurse]"
      exit 0
      ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

if [[ "$INFRA" -eq 1 ]]; then
  terraform -chdir=terraform init -input=false
  terraform -chdir=terraform apply -auto-approve
elif [[ -z "${S3_BUCKET:-}" && ! -d terraform/.terraform ]]; then
  terraform -chdir=terraform init -input=false >/dev/null 2>&1 || true
fi

if [[ "${SKIP_CHECK:-0}" != "1" ]]; then
  node scripts/check.mjs
fi
npm run build

S3_BUCKET="${S3_BUCKET:-$(terraform -chdir=terraform output -raw s3_bucket_name 2>/dev/null || true)}"
CLOUDFRONT_DISTRIBUTION_ID="${CLOUDFRONT_DISTRIBUTION_ID:-$(terraform -chdir=terraform output -raw cloudfront_distribution_id 2>/dev/null || true)}"

if [[ -z "$S3_BUCKET" ]]; then
  echo "ERROR: S3_BUCKET not set and terraform output unavailable." >&2
  echo "Run './deploy.sh --infra' once to initialize Terraform and provision deep-screen.cognotik.com." >&2
  exit 1
fi

aws s3 cp install.sh "s3://${S3_BUCKET}/install.sh" \
  --content-type "text/x-shellscript; charset=utf-8" \
  --cache-control "no-cache"

for md_file in dist/*.md; do
  if [[ -f "$md_file" ]]; then
    aws s3 cp "$md_file" "s3://${S3_BUCKET}/$(basename "$md_file")" \
      --content-type "text/markdown; charset=utf-8" \
      --cache-control "no-cache"
  fi
done

if [[ -d dist/assets ]]; then
  aws s3 sync dist/assets "s3://${S3_BUCKET}/assets" \
    --cache-control "public,max-age=31536000,immutable"
fi

aws s3 sync dist "s3://${S3_BUCKET}" \
  --delete \
  --exclude "assets/*" \
  --exclude "install.sh" \
  --exclude "*.md" \
  --cache-control "no-cache"

if [[ -n "$CLOUDFRONT_DISTRIBUTION_ID" ]]; then
  aws cloudfront create-invalidation \
    --no-cli-pager \
    --distribution-id "$CLOUDFRONT_DISTRIBUTION_ID" \
    --paths "/*"
fi
