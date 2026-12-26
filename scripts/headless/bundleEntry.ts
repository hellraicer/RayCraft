/**
 * Entry of the installed bundle `headless/raycraft-headless.mjs` (built by
 * `scripts/headless/build-headless-bundle.mjs`, never run from the repo):
 *
 *   node raycraft-headless.mjs mcp   MCP server over stdio
 *   node raycraft-headless.mjs api   HTTP API (only with RAYCRAFT_HEADLESS_API=1)
 *   node raycraft-headless.mjs cli … the TypeScript CLI the tools call for scenes and slicing
 *
 * The German texts the servers read from the repo (`de.po`, `sliceFailure.ts`) are built in.
 */
// Filled in by the bundler (virtual module), see build-headless-bundle.mjs.
import { failure, po } from 'raycraft-embedded:texts';

import { useEmbeddedTexts } from './germanErrors';

async function run(): Promise<void> {
  const mode = process.argv[2];
  if (mode === 'cli') {
    // The CLI reads its arguments from argv[2…].
    process.argv.splice(2, 1);
    await import('../dragonfruit-ts-cli');
    return;
  }
  useEmbeddedTexts({ po, failure });
  if (mode === 'mcp') {
    (await import('./mcpServer')).main();
  } else if (mode === 'api') {
    (await import('./httpServer')).main();
  } else {
    process.stderr.write('Aufruf: raycraft-headless.mjs mcp | api | cli …\n');
    process.exit(2);
  }
}

void run();
