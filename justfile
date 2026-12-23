set dotenv-load := true

backend := "mnemosyne-backend"
server := "mnemosyne-server"
web := "mnemosyne-web"

default:
    @just --list

install:
    cd {{web}} && npm ci
    cd {{backend}} && uv sync

# The whole server, from source
dev *options:
    cd {{server}} && cargo run -- serve {{options}}

# The app that the server embeds
web-build:
    cd {{web}} && npm run build

# The tests create databases of their own
test *options:
    cd {{server}} && DATABASE_URL="postgresql://$POSTGRES_USER:$POSTGRES_PASSWORD@localhost:5433/mnemosyne" TEST_S3_ENDPOINT=localhost:9000 cargo test {{options}}

lint:
    cd {{server}} && cargo fmt --check && cargo clippy --all-targets -- -D warnings

format:
    cd {{server}} && cargo fmt

audit:
    cd {{server}} && cargo audit

quality: lint audit

# Behavior tests against the server (its own database `mnemosyne_bdd` is emptied first)
test-bdd:
    cd {{server}} && cargo build
    docker exec mnemosyne-postgres psql -U "$POSTGRES_USER" -d mnemosyne -c 'DROP DATABASE IF EXISTS mnemosyne_bdd' -c 'CREATE DATABASE mnemosyne_bdd'
    cd {{backend}} && DATABASE_URL="postgresql+asyncpg://$POSTGRES_USER:$POSTGRES_PASSWORD@localhost:5433/mnemosyne_bdd" uv run pytest tests/bdd -m bdd --server-binary ../mnemosyne-server/target/debug/mnemosyne

test-bdd-staging:
    cd {{backend}} && uv run pytest tests/bdd -m bdd --server-url=$STAGING_SERVER_URL

# Browser tests against the server, with invented data
test-web *options: web-build
    cd {{server}} && cargo build
    cd {{backend}} && PARITY_POSTGRES="$POSTGRES_USER:$POSTGRES_PASSWORD@127.0.0.1:5433" PARITY_OBJECT_STORAGE=127.0.0.1:9000 uv run python ../mnemosyne-server/parity/browser.py {{options}}

# Compare with the Python release: `rust` compares answers, `sync` what is stored
parity *options="rust":
    cd {{server}} && cargo build
    cd {{backend}} && PARITY_POSTGRES="$POSTGRES_USER:$POSTGRES_PASSWORD@127.0.0.1:5433" PARITY_OBJECT_STORAGE=127.0.0.1:9000 uv run python ../mnemosyne-server/parity/stack.py {{options}}

# Memory of the image during large syncs; takes about 25 minutes
memory-test:
    docker build -t mnemosyne:dev .
    cd {{backend}} && PARITY_POSTGRES="$POSTGRES_USER:$POSTGRES_PASSWORD@127.0.0.1:5433" PARITY_OBJECT_STORAGE=127.0.0.1:9000 uv run python ../mnemosyne-server/parity/memory.py

# Checks of the Python release, until it is removed
python-quality:
    cd {{backend}} && uv run ruff check . && uv run mypy app && uv run pytest tests/unit --cov --cov-report=term-missing

# Only the stores
docker-up:
    docker compose up -d --wait

# The stores and the server
up:
    docker compose --profile app up -d --build --wait

docker-down:
    docker compose --profile app down

docker-logs service="":
    docker compose logs -f {{service}}

openspec-validate:
    openspec validate --all --strict

# Back up the Postgres database (pg_dump -Fc + retention). See docs/backup-dr.md
backup dir="./backups":
    ./scripts/backup.sh {{dir}}

# Restore a pg_dump archive (DESTRUCTIVE). See docs/backup-dr.md
restore dump:
    ./scripts/restore.sh {{dump}}
