/**
 * The entry a user copies into Claude Desktop's configuration (`mcpServers`), built from the
 * paths of this installation (`headless_info_command`). RayCraft never writes that file itself.
 */
export type HeadlessInfo = {
  available: boolean;
  headlessDir: string;
  nodeExe: string;
  script: string;
  apiStarter: string;
  dataDir: string;
  workDir: string;
  tokenFile: string;
  /** Variables in RayCraft's own environment that changed the folders or the token. */
  envOverrides: string[];
};

/** Name of the server entry under `mcpServers`. */
export const MCP_SERVER_KEY = 'raycraft';

/** `{ "mcpServers": { "raycraft": { command, args } } }`, pretty-printed (JSON escapes backslashes). */
export function claudeDesktopEntry(info: Pick<HeadlessInfo, 'nodeExe' | 'script'>): string {
  return JSON.stringify(
    { mcpServers: { [MCP_SERVER_KEY]: { command: info.nodeExe, args: [info.script, 'mcp'] } } },
    null,
    2,
  );
}
