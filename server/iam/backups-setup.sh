#!/usr/bin/env bash
# Run in AWS CloudShell by the block bootstrap.sh prints: bash backups-setup.sh CONSOLE_DOMAIN
# Sets up where the Shared Server's nightly database backups go:
#   - a private S3 bucket, labeled with the Console's domain, that deletes each backup after 30 days
#   - an IAM user that can add and read backups but never delete or replace one
# and prints that user's new access key for bootstrap.sh to ask for. Safe to run again: it reuses
# the bucket and user it made before, and refuses ones another Console made.
# backup-user.json and backups-bucket.json must be beside it. Indented with spaces, not tabs,
# because a tab pasted into a terminal can start tab completion.
set -euo pipefail

DOMAIN="${1:?Usage: bash backups-setup.sh CONSOLE_DOMAIN}"
REGION=us-east-1
TAG_KEY=cwh3-console
# CloudShell may be in another region; the bucket lives in this one.
export AWS_REGION=$REGION AWS_DEFAULT_REGION=$REGION
DAYS_KEPT=30

ACCOUNT=$(aws sts get-caller-identity --query Account --output text)
# Bucket names stop at 63 characters: 31 for the prefix and account, at most 32 for the domain.
slug=$(printf '%s' "$DOMAIN" | tr 'A-Z.' 'a-z-' | tr -cd 'a-z0-9-' | cut -c 1-32 | sed 's/-*$//')
BUCKET="cwh3cloud-backups-$ACCOUNT-$slug"
BACKUP_USER="cwh3-backup-$DOMAIN"
BACKUP_USER="${BACKUP_USER:0:64}"

echo "Backups bucket: $BUCKET"
if aws s3api head-bucket --bucket "$BUCKET" >/dev/null 2>&1; then
  owner=$(aws s3api get-bucket-tagging --bucket "$BUCKET" \
    --query "TagSet[?Key=='$TAG_KEY'].Value | [0]" --output text 2>/dev/null || true)
  if [[ "$owner" != "$DOMAIN" ]]; then
    echo "Stopped: $BUCKET already exists and wasn't made for $DOMAIN. Nothing was changed." >&2
    exit 1
  fi
else
  aws s3api create-bucket --bucket "$BUCKET" --region "$REGION" >/dev/null
  aws s3api wait bucket-exists --bucket "$BUCKET"
fi
aws s3api put-bucket-tagging --bucket "$BUCKET" \
  --tagging "TagSet=[{Key=$TAG_KEY,Value=$DOMAIN}]"
aws s3api put-public-access-block --bucket "$BUCKET" --public-access-block-configuration \
  BlockPublicAcls=true,IgnorePublicAcls=true,BlockPublicPolicy=true,RestrictPublicBuckets=true
aws s3api put-bucket-lifecycle-configuration --bucket "$BUCKET" --lifecycle-configuration "{
  \"Rules\": [{
    \"ID\": \"delete-backups-after-$DAYS_KEPT-days\",
    \"Status\": \"Enabled\",
    \"Filter\": {\"Prefix\": \"databases/\"},
    \"Expiration\": {\"Days\": $DAYS_KEPT},
    \"AbortIncompleteMultipartUpload\": {\"DaysAfterInitiation\": 1}
  }]
}"

echo "Backup user: $BACKUP_USER"
if aws iam get-user --user-name "$BACKUP_USER" >/dev/null 2>&1; then
  owner=$(aws iam list-user-tags --user-name "$BACKUP_USER" \
    --query "Tags[?Key=='$TAG_KEY'].Value | [0]" --output text)
  if [[ "$owner" != "$DOMAIN" ]]; then
    echo "Stopped: the IAM user $BACKUP_USER already exists and wasn't made for $DOMAIN." >&2
    exit 1
  fi
else
  aws iam create-user --user-name "$BACKUP_USER" --tags "Key=$TAG_KEY,Value=$DOMAIN" >/dev/null
  aws iam wait user-exists --user-name "$BACKUP_USER"
fi
sed "s/BUCKET/$BUCKET/g" backup-user.json >backup-user.filled.json
aws iam put-user-policy --user-name "$BACKUP_USER" --policy-name cwh3-backups \
  --policy-document file://backup-user.filled.json

# The bucket refuses any upload from the backup user that would replace a backup. IAM can take a
# few seconds to know a new user, so this tries for up to a minute.
USER_ARN=$(aws iam get-user --user-name "$BACKUP_USER" --query User.Arn --output text)
sed -e "s/BUCKET/$BUCKET/g" -e "s|BACKUP_USER_ARN|$USER_ARN|g" backups-bucket.json >backups-bucket.filled.json
for try in $(seq 1 12); do
  aws s3api put-bucket-policy --bucket "$BUCKET" --policy file://backups-bucket.filled.json 2>/dev/null && break
  ((try < 12)) || { echo "Stopped: AWS wouldn't take the bucket's policy. Paste the block again in a minute." >&2; exit 1; }
  sleep 5
done

# A new key replaces any older one, which stops working.
for old in $(aws iam list-access-keys --user-name "$BACKUP_USER" --query 'AccessKeyMetadata[].AccessKeyId' --output text); do
  aws iam delete-access-key --user-name "$BACKUP_USER" --access-key-id "$old"
done
read -r key_id secret < <(aws iam create-access-key --user-name "$BACKUP_USER" \
  --query 'AccessKey.[AccessKeyId,SecretAccessKey]' --output text)
echo
echo "Backup key, for the server's backups (any older backup key has stopped working):"
echo "  Backup AccessKeyId:     $key_id"
echo "  Backup SecretAccessKey: $secret"
