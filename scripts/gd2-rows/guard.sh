#!/usr/bin/env bash
# Usage: GD2_WORK=DIR guard.sh COMMAND [ARG ...]
# Runs COMMAND in a new user namespace and a new network namespace. The check runs in the process that
# becomes COMMAND by exec: COMMAND starts only where that process's network namespace differs from the
# caller's and lists `lo` as its one interface. Each start prints one line of that proof on standard error.
# The AWS CLI's metadata service is disabled, its credentials and configuration files are one empty file
# under GD2_WORK, and every other AWS credential variable is unset.
set -eu
work=${GD2_WORK:?}
mkdir -p "$work/etc"
: >"$work/etc/empty-credentials"
unset AWS_PROFILE AWS_DEFAULT_PROFILE AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_SESSION_TOKEN AWS_SECURITY_TOKEN
unset AWS_WEB_IDENTITY_TOKEN_FILE AWS_ROLE_ARN AWS_CONTAINER_CREDENTIALS_RELATIVE_URI AWS_CONTAINER_CREDENTIALS_FULL_URI
unset AWS_CONTAINER_AUTHORIZATION_TOKEN AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE AWS_EC2_METADATA_SERVICE_ENDPOINT
export AWS_EC2_METADATA_DISABLED=true
export AWS_SHARED_CREDENTIALS_FILE=$work/etc/empty-credentials
export AWS_CONFIG_FILE=$work/etc/empty-credentials
exec /usr/bin/unshare --user --map-user="$(id -u)" --map-group="$(id -g)" --net -- /bin/bash -c '
  me=$(readlink /proc/self/ns/net)
  faces=$(tail -n +3 /proc/net/dev | cut -d: -f1 | tr -d " " | tr "\n" " ")
  if [ "$me" = "$0" ] || [ "$faces" != "lo " ] || [ -s "$AWS_SHARED_CREDENTIALS_FILE" ]; then
    echo "guard: refused: network namespace $me (the caller holds $0), interfaces: $faces" >&2
    exit 99
  fi
  echo "guard: network namespace $me (the caller holds $0), interfaces: $faces" >&2
  exec "$@"' "$(readlink /proc/self/ns/net)" "$@"
