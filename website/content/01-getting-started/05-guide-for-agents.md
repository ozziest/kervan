+++
title = "Guide for coding agents"
description = "LLM.md and the llm/ folder: the guide coding agents read, shipped inside the kervan crate so it always matches your version."
+++

Kervan ships a guide written for coding agents (Claude Code, Cursor, Copilot and others): how to
write every feature, the build checks and the mistakes to avoid. It lives **inside the `kervan`
crate**, so the guide an agent reads always belongs to the version in your `Cargo.lock`.

## What is in it

The guide is one short main file and one file per feature:

| File | What it holds |
|---|---|
| `LLM.md` | The rules, the project layout, the workflow, testing, what does not exist yet, the common mistakes, and an index: which file covers which task |
| `llm/resources.md` | Resources and endpoints: which method exists on which endpoint, soft delete, views, custom routes, upsert |
| `llm/hooks.md`, `llm/forms.md`, `llm/queries.md` | Hooks and middlewares; validation; pages, filters and includes |
| `llm/relations.md`, `llm/nested-writes.md`, `llm/bulk.md` | Relations and links; nested writes; bulk and filtered writes |
| `llm/auth.md`, `llm/access.md` | Sign-in; row scopes, the actor and policies |
| `llm/errors.md` | Every error `code` and every `KERVAN-E…` build check |
| the rest of `llm/` | One file each: app files, schema and migrations, cache, search, MCP, the JS client, the inspector, databases, concurrent edits |

An agent reads `LLM.md` first, then only the files its task needs. The main file is less than a
tenth of the whole guide, so a task that touches one or two features reads a fraction of
it instead of all of it. Its index tells the agent when a file is required, for example "any
endpoint: read `llm/resources.md`".

The examples in the guide are copies of the golden project's code, and a test fails when they
differ. Another test fails when a link between the files is broken, or when a file of `llm/` is
missing from the index.

## The LLM.md in your project

`kervan new` writes an `LLM.md` to the project's root. It is not a copy of the guide but a
pointer to it:

````markdown title=LLM.md
# Kervan documentation

This file is only a pointer. The Kervan guide (`LLM.md` and the `llm/` folder next to it) ships
inside the `kervan` crate, so it always matches the version in `Cargo.lock`. Read that copy:

```sh
cargo metadata --format-version 1 \
  | jq -r '.packages[] | select(.name=="kervan") | .manifest_path' \
  | xargs dirname
```

The command above prints the crate's folder (with the Kervan CLI installed, `kervan llm` prints
it too); the guide is `LLM.md` in it (usually
`~/.cargo/registry/src/index.crates.io-*/kervan-<version>/LLM.md`). Read that file first; it says
which file of its `llm/` folder covers each feature. Do not use the copy of another version that
may also be in the registry.
````

Agents open `LLM.md` at the root of a project
on their own, follow the pointer, and read the guide of the exact version you build with.
Nothing goes out of date when you upgrade: raise `kervan` in `Cargo.toml` and the next
`cargo` command downloads the new crate with its new guide.

- `cargo metadata` resolves the version in `Cargo.lock`, whether `kervan` comes from crates.io,
  git or a local path. Once the crate is downloaded it works offline.
- The registry can hold several `kervan-<version>` folders; the pointer tells the agent to use
  the one `cargo metadata` names, never another.
- The command needs `jq`. Without it, `kervan llm` prints the same folder.
- Your own notes for agents belong in another file (`CLAUDE.md`, `AGENTS.md` ...): Kervan never
  rewrites them.

## `kervan llm`

Prints the folder of the guide for the `kervan` version in `Cargo.lock`:

```shell
kervan llm
```

```text title=terminal
The guide of Kervan 0.0.7: /home/me/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/kervan-0.0.7
Read LLM.md there first; it says which file of llm/ covers each feature.
```

It also writes the pointer when the project has no `LLM.md`, and replaces an **old full copy**
of the guide (older projects kept one; it names its version on the line `Kervan version: X`):

```text title=terminal
LLM.md replaced: it was a copy of the guide of Kervan 0.0.6; it is now a pointer to the guide of the kervan version in use
The guide of Kervan 0.0.7: /home/me/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/kervan-0.0.7
Read LLM.md there first; it says which file of llm/ covers each feature.
```

An `LLM.md` that is neither the pointer nor a copy of the guide (one you wrote yourself) is left
alone.

Errors:

- the project does not depend on `kervan`;
- it builds with two `kervan` versions (keep one in `Cargo.toml`);
- its `kervan` version is 0.0.2 or older, which ship no guide in the crate (upgrade `kervan`).

## The warning about an old copy

A project that still keeps a full copy of the guide from another version gets a warning, without
failing, from `kervan schema check` (so CI shows it) and from `cargo run` when the server starts
in a debug build:

```text title=terminal
warning: LLM.md is a copy of the guide of Kervan 0.0.6, but this project uses Kervan 0.0.7. Run `kervan llm` to replace it with a pointer to the guide of the version in use.
```

The pointer, a copy of the same version, or no `LLM.md` at all gives no warning.

## Reading it on the web

The same guide is on this site: `LLM.md` (the link at the top of every page), with its files under
`llm/`. It is the guide
of the latest release; an agent working in a project should read the one in the crate.
