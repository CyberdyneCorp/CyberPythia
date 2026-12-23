#!/usr/bin/env bash
#
# Mnemosyne database restore — restore a pg_dump custom-format archive.
#
# The dump is restored into a new database, which replaces the current one only when everything
# succeeded. The current one is kept under another name, so this can be undone.
#
# Usage:
#   scripts/restore.sh <DUMP_FILE>
#
# Env (defaults suit the standard compose deployment):
#   PGCONTAINER   docker container name  (default: mnemosyne-postgres)
#   PGUSER        database user          (default: mnemosyne)
#   PGDATABASE    database name          (default: mnemosyne)
#
# Stop the server before. When it starts again, it applies the migrations that the dump lacks.
# Ensure TOKEN_ENCRYPTION_KEY matches the one in force when the dump was taken,
# or stored GitHub credentials will not decrypt (reconnect them). See
# docs/backup-dr.md.
set -euo pipefail

PGCONTAINER="${PGCONTAINER:-mnemosyne-postgres}"
PGUSER="${PGUSER:-mnemosyne}"
PGDATABASE="${PGDATABASE:-mnemosyne}"
DUMP="${1:-}"

if [ -z "$DUMP" ] || [ ! -f "$DUMP" ]; then
  echo "usage: scripts/restore.sh <DUMP_FILE>" >&2
  exit 1
fi
if ! docker ps --format '{{.Names}}' | grep -qx "$PGCONTAINER"; then
  echo "error: container '$PGCONTAINER' is not running" >&2
  exit 1
fi

run_sql() {
  docker exec "$PGCONTAINER" psql -U "$PGUSER" -d postgres -v ON_ERROR_STOP=1 -qAt -c "$1"
}

connections="$(run_sql "SELECT count(*) FROM pg_stat_activity WHERE datname = '$PGDATABASE'")"
if [ "$connections" != "0" ]; then
  echo "error: '$PGDATABASE' has $connections open connection(s): stop the server first" >&2
  exit 1
fi

stamp="$(date -u +%Y%m%d%H%M%S)"
new="${PGDATABASE}_restore_$stamp"
old="${PGDATABASE}_before_$stamp"

echo "→ restoring '$DUMP' into the new database '$new'"
run_sql "CREATE DATABASE \"$new\" TEMPLATE template0"
if ! docker exec -i "$PGCONTAINER" pg_restore -U "$PGUSER" -d "$new" \
  --no-owner --exit-on-error < "$DUMP"; then
  run_sql "DROP DATABASE \"$new\""
  echo "error: the restore failed, '$PGDATABASE' is unchanged" >&2
  exit 1
fi

run_sql "ALTER DATABASE \"$PGDATABASE\" RENAME TO \"$old\""
run_sql "ALTER DATABASE \"$new\" RENAME TO \"$PGDATABASE\""

echo "✓ restore complete. Start the server, which applies the missing migrations."
echo "  The database from before is kept. Once all is well, delete it:"
echo "  docker exec $PGCONTAINER dropdb -U $PGUSER $old"
