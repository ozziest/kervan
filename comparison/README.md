# Comparison

The same API built three ways, to count the code each one needs. The homepage section
"Measured, not claimed" comes from these numbers.

| Folder | What it is |
|---|---|
| `kervan/` | A frozen copy of `golden/` (source and migrations, commit c4b12d5) |
| `node/` | The same API in TypeScript: Fastify 5, Knex |
| `rust/` | The same API in Rust without a framework: axum 0.8, sqlx 0.8, sea-query |
| `parity/` | A black-box HTTP suite; all three projects give the same transcript |
| `count.py` | Counts code lines (no blank lines, no comments) per project and part |

This folder is a snapshot. It does not follow `golden/`, and the copies are not kept in step
with later Kervan changes. `kervan/` is kept for counting only; it is not built from here.
`rust/` is its own Cargo workspace, outside the Kervan workspace.

## Count

    python3 count.py        # add -v for every file

## Check parity

`parity/run.sh <name> <port> <start command>` starts a server on a fresh SQLite database
(or `DB_URL`), runs the suite and writes `parity/<name>.txt`. Diff two transcripts.

    cd node && npm install && MIGRATE="node --import tsx src/main.ts migrate" \
      ../parity/run.sh node 3200 "node --import tsx src/main.ts"
    cd rust && cargo build && MIGRATE="target/debug/golden-rust migrate" \
      ../parity/run.sh rust 3300 target/debug/golden-rust
