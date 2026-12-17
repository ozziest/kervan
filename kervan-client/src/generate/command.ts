/// <reference types="node" />
/**
 * The `kervan-client generate` command: TypeScript types for `kervan-client` from a Kervan app's OpenAPI
 * document, read from a URL or a file. It needs no access to the app's code.
 */

import { readFileSync, writeFileSync } from "node:fs";

import { generate, type Json } from "./index.ts";

const USAGE = `usage: kervan-client generate (--url <url> [--header "<Name>: <value>"]... | --file <path>) [--out <path>]

  --url     the app's OpenAPI document, e.g. https://staging.example.com/api/openapi.json
  --header  a request header for --url, e.g. "Authorization: Bearer $TOKEN" (repeatable)
  --file    the document as a file, e.g. one written by \`cargo run -- kervan openapi\`
  --out     where to write the types (default: standard output)`;

interface Options {
  url?: string;
  file?: string;
  out?: string;
  headers: [string, string][];
}

/** The options of `args` (the arguments after `kervan-client`). */
export function parseArgs(args: string[]): Options {
  const [command, ...rest] = args;
  if (command !== "generate") throw new Error(USAGE);
  const options: Options = { headers: [] };
  for (let i = 0; i < rest.length; i++) {
    const flag = rest[i];
    const value = rest[i + 1];
    if (value === undefined || value.startsWith("--")) throw new Error(`${flag} needs a value.\n\n${USAGE}`);
    i++;
    if (flag === "--url" || flag === "--file" || flag === "--out") {
      const name = flag.slice(2) as "url" | "file" | "out";
      if (options[name] !== undefined) throw new Error(`${flag} is given twice.\n\n${USAGE}`);
      options[name] = value;
    } else if (flag === "--header") {
      const colon = value.indexOf(":");
      if (colon < 1) throw new Error(`--header expects "<Name>: <value>", got "${value}"`);
      options.headers.push([value.slice(0, colon).trim(), value.slice(colon + 1).trim()]);
    } else {
      throw new Error(`unknown argument ${flag}.\n\n${USAGE}`);
    }
  }
  if ((options.url === undefined) === (options.file === undefined)) {
    throw new Error(`give either --url or --file.\n\n${USAGE}`);
  }
  if (options.file !== undefined && options.headers.length > 0) {
    throw new Error(`--header goes with --url only.\n\n${USAGE}`);
  }
  return options;
}

async function load(options: Options): Promise<Json> {
  let text: string;
  let source: string;
  if (options.file !== undefined) {
    source = options.file;
    text = readFileSync(options.file, "utf8");
  } else {
    source = options.url as string;
    const response = await fetch(source, { headers: options.headers, signal: AbortSignal.timeout(30_000) });
    if (!response.ok) throw new Error(`${source} answered ${response.status} ${response.statusText}`);
    text = await response.text();
  }
  try {
    return JSON.parse(text) as Json;
  } catch {
    throw new Error(`${source} is not JSON`);
  }
}

export async function main(args: string[]): Promise<void> {
  const options = parseArgs(args);
  const types = generate(await load(options));
  if (options.out === undefined) process.stdout.write(types);
  else {
    writeFileSync(options.out, types);
    process.stderr.write(`wrote ${options.out}\n`);
  }
}
