#!/usr/bin/env bash
#
# Tests backup.sh and restore.sh against a disposable PostgreSQL container.
set -euo pipefail
cd "$(dirname "$0")"

export PGCONTAINER="mnemosyne-restore-test-$$" PGUSER=mnemosyne PGDATABASE=mnemosyne
work="$(mktemp -d)"
trap 'docker rm -f "$PGCONTAINER" > /dev/null; rm -r "$work"' EXIT
docker run -d --name "$PGCONTAINER" -e POSTGRES_USER=$PGUSER -e POSTGRES_PASSWORD=x \
  pgvector/pgvector:pg16 > /dev/null
# The image restarts PostgreSQL once after its setup, and only then listens on TCP.
until docker exec "$PGCONTAINER" pg_isready -q -h 127.0.0.1 -U $PGUSER; do sleep 0.5; done

sql() { docker exec "$PGCONTAINER" psql -U $PGUSER -d $PGDATABASE -v ON_ERROR_STOP=1 -qAt -c "$1"; }
expect() { [ "$2" = "$3" ] || { echo "FAILED: $1: expected '$3', got '$2'" >&2; exit 1; }; }

sql "CREATE EXTENSION vector; CREATE TABLE repositories (id int PRIMARY KEY, name text);
     INSERT INTO repositories SELECT n, repeat('x', 40) || n FROM generate_series(1, 500) n"
./backup.sh "$work" > /dev/null
dump="$(ls "$work"/*.dump)"

# A newer release changed rows and added a table that refers to an old one.
sql "DELETE FROM repositories WHERE id > 10;
     CREATE TABLE jobs (repository_id int REFERENCES repositories)"

head -c 2000 "$dump" > "$work/broken"
if ./restore.sh "$work/broken" > /dev/null 2>&1; then echo "FAILED: a broken dump" >&2; exit 1; fi
expect "rows after a failed restore" "$(sql 'SELECT count(*) FROM repositories')" 10

docker exec -d "$PGCONTAINER" psql -U $PGUSER -d $PGDATABASE -c 'SELECT pg_sleep(3)'
sleep 1
if ./restore.sh "$dump" > /dev/null 2>&1; then echo "FAILED: while in use" >&2; exit 1; fi
sleep 3

./restore.sh "$dump" > /dev/null
expect "rows after the restore" "$(sql 'SELECT count(*) FROM repositories')" 500
expect "tables of the newer release" "$(sql "SELECT to_regclass('jobs') IS NULL")" t
expect "databases kept" "$(sql "SELECT count(*) FROM pg_database WHERE datname LIKE '%_before_%'")" 1
echo "✓ backup and restore work"
