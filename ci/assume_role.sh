#!/bin/sh
set -eu
: "${AWS_ROLE_ARN:?falta rol OIDC}"
: "${GITLAB_OIDC_TOKEN:?falta ID token de GitLab}"
aws sts assume-role-with-web-identity \
  --role-arn "$AWS_ROLE_ARN" \
  --role-session-name "gitlab-${CI_PIPELINE_ID:-local}" \
  --web-identity-token "$GITLAB_OIDC_TOKEN" \
  --query 'Credentials.[AccessKeyId,SecretAccessKey,SessionToken]' --output text > /tmp/kl-ci-role
read -r AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_SESSION_TOKEN < /tmp/kl-ci-role
rm -f /tmp/kl-ci-role
export AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_SESSION_TOKEN
