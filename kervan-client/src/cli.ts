#!/usr/bin/env node
/// <reference types="node" />
/** The `kervan-client` command: `kervan-client generate --url <url> --out src/api.ts`. */

import { main } from "./generate/command.ts";

main(process.argv.slice(2)).catch((error: unknown) => {
  process.stderr.write(`kervan-client: ${error instanceof Error ? error.message : String(error)}\n`);
  process.exit(1);
});
