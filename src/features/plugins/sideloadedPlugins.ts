import { invoke } from '@tauri-apps/api/core';

/**
 * Sideloaded complex plugins — signed `.dfplugin` packages imported at runtime.
 *
 * The format and trust model live in `docs/dev/plugins-sideloaded.md`. This
 * module is the renderer half of the host commands in
 * `src-tauri/src/plugin_sideload.rs`; nothing here executes the plugin, it only
 * verifies, extracts and records what the host installed.
 */

export type SideloadedCapability = 'slicerEncoder' | 'networkOperations' | 'fileType' | 'sceneRead' | 'meshRead';

/** Capabilities that let a plugin ask RayCraft for scene data (proto 3, `20_lesevertrag_v1.md`). */
export const READ_CAPABILITIES: readonly SideloadedCapability[] = ['sceneRead', 'meshRead'];

export function declaresReadCapability(capabilities: readonly string[] | undefined): boolean {
  return (capabilities ?? []).some((capability) => (READ_CAPABILITIES as readonly string[]).includes(capability));
}

export type SideloadedFormat = {
  id: string;
  extensions: string[];
  displayName?: string | null;
  /** The format can carry more than one material (a Multi-Tank machine). */
  multiTank?: boolean;
  /** Output versions the printer profile's Format Version dropdown offers. */
  formatVersions?: Array<{ id: string; label: string; isDefault?: boolean }>;
  /** The selected version doubles as the output file extension (`exf` / `exm`). */
  fileExtensionFromVersion?: boolean;
};

export type SideloadedManifest = {
  formatVersion: number;
  id: string;
  name: string;
  version: string;
  description?: string;
  vendor: { name: string; homepage?: string | null };
  minAppVersion: string;
  capabilities: SideloadedCapability[];
  entry: { kind: 'process'; proto: number; transport: 'shm' | 'pipe' };
  publisher: { key: string };
  payload: {
    sha256: string;
    bytes: number;
    seal?: { alg: string; kdf: string; salt: string; m: number; t: number; p: number } | null;
  };
  formats: SideloadedFormat[];
  /**
   * The network backend the package hosts. `mode` is what a printer profile
   * stores in `networkSupport`; the renderer turns the block into the same
   * adapter shape the compiled plugins register.
   */
  network?: {
    pluginId: string;
    mode?: string;
    displayName?: string;
    hostnames?: string[];
    operations?: Record<string, string | null | undefined>;
    remoteMaterials?: unknown;
    monitoring?: unknown;
  } | null;
  fileTypes?: Array<{ extension: string; displayName: string; isSceneFile?: boolean }>;
  /** Scene data the host bakes into a job when a settings path asks for it. */
  jobMetadataPayloads?: Array<{ settingPath: string; payloadPath: string; payload: string }>;
  /** Material pane schema per output format, in the compiled plugins' own shape. */
  materialSettings?: {
    byOutput?: Record<string, unknown>;
    byOutputAndMode?: Record<string, Record<string, unknown>>;
  };
  /** Printer presets the package contributes; the renderer normalises them. */
  printerPresets?: unknown[];
  /** Material templates the package contributes. */
  materialTemplates?: unknown[];
  /** Lowest host interface level the package needs (read contract v1 = 1). Enforced for proto 3 and later. */
  hostApi?: number;
};

export type SideloadedInspect = {
  manifest: SideloadedManifest;
  publisherFingerprint: string;
  sealed: boolean;
  replacesExisting: boolean;
  /** Version of the installed package this import would replace. */
  installedVersion?: string;
  /** The package is older than the installed one; reported, not refused. */
  downgrade?: boolean;
};

export type InstalledSideloadedPlugin = {
  manifest: SideloadedManifest;
  publisherFingerprint: string;
  importedAt: string;
  sealed: boolean;
  /** Why the host does not start this plugin (for example an unsupported protocol). Absent when it runs. */
  disabledReason?: string;
  /** The plugin's data dir (`plugin-data/<id>`) exists and is not empty; removing asks about it. */
  hasData?: boolean;
};

/** What a removal did. The plugin itself is gone whenever the promise resolves. */
export type SideloadedRemoval = {
  dataDeleted: boolean;
  /** The data was asked to go but is still there, and why. */
  dataError?: string;
};

export function getSideloadAllowance(): Promise<boolean> {
  return invoke<boolean>('sideloaded_plugin_allowance');
}

export function setSideloadAllowance(allow: boolean): Promise<boolean> {
  return invoke<boolean>('sideloaded_plugin_set_allowance', { allow });
}

/** Opens the file picker; resolves `null` when the user cancels. */
export function pickSideloadPackage(): Promise<string | null> {
  return invoke<string | null>('sideloaded_plugin_pick');
}

export function inspectSideloadPackage(path: string): Promise<SideloadedInspect> {
  return invoke<SideloadedInspect>('sideloaded_plugin_inspect', { path });
}

export function installSideloadPackage(
  path: string,
  passphrase?: string,
): Promise<InstalledSideloadedPlugin> {
  return invoke<InstalledSideloadedPlugin>('sideloaded_plugin_install', {
    path,
    passphrase: passphrase && passphrase.length > 0 ? passphrase : null,
  });
}

export function listSideloadedPlugins(): Promise<InstalledSideloadedPlugin[]> {
  return invoke<InstalledSideloadedPlugin[]>('sideloaded_plugin_list');
}

/** Removes a plugin. Its data is kept unless `deleteData` is true. */
export function removeSideloadedPlugin(
  id: string,
  deleteData = false,
): Promise<SideloadedRemoval | null> {
  return invoke<SideloadedRemoval | null>('sideloaded_plugin_remove', { id, deleteData });
}

/** Installed plugins the host does not start contribute nothing to the registries. */
export function startablePlugins(plugins: InstalledSideloadedPlugin[]): InstalledSideloadedPlugin[] {
  return plugins.filter((plugin) => !plugin.disabledReason);
}

/**
 * Opens a file through a package's importer.
 *
 * The bytes go as a raw body (a scene is tens of MB and JSON numbers would double
 * it); the plugin id and file name travel in headers, percent-encoded.
 */
export function importSideloadedFile(
  pluginId: string,
  fileName: string,
  bytes: Uint8Array,
): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>('sideloaded_plugin_import_file', bytes, {
    headers: {
      'x-plugin-id': pluginId,
      'x-file-name': encodeURIComponent(fileName),
    },
  });
}

/**
 * First 16 hex characters of the publisher fingerprint, grouped in fours
 * (`fe81 2c12 f3ab 4ce6`). Sixteen hex is 64 bits: enough to compare against the
 * vendor's published value by eye, short enough to read in a dialog.
 */
export function shortFingerprint(fingerprint: string): string {
  return fingerprint.slice(0, 16).replace(/(.{4})(?=.)/g, '$1 ');
}

/** The user's read permission for one plugin, as the host stores it (`plugin_sideload.rs`). */
export type PluginReadPermission = {
  pluginId: string;
  granted: boolean;
  /** The plugin can ask at all: proto 3, declares a read capability, not blocked. */
  applicable: boolean;
  capabilities: string[];
  /** Why an earlier permission no longer holds. */
  revokedBecause?: 'keyChanged' | 'newCapability';
};

export function getPluginReadPermission(pluginId: string, capability?: 'meshRead'): Promise<PluginReadPermission> {
  return invoke<PluginReadPermission>('plugin_read_permission_get', capability ? { pluginId, capability } : { pluginId });
}

export function setPluginReadPermission(pluginId: string, granted: boolean, capability?: 'meshRead'): Promise<PluginReadPermission> {
  return invoke<PluginReadPermission>('plugin_read_permission_set', capability ? { pluginId, granted, capability } : { pluginId, granted });
}

/** A plugin that can run "Analyze with plugin": proto 3 and `sceneRead`. */
export function isSceneReadPlugin(plugin: InstalledSideloadedPlugin): boolean {
  return plugin.manifest.entry.proto >= 3 && plugin.manifest.capabilities.includes('sceneRead');
}
