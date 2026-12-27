# Installation

> **RayCraft:** This page is from the original **DragonFruit** documentation (Open Resin Alliance) and describes DragonFruit. Links to downloads, Discord, support or donations belong to the original project, not to RayCraft. RayCraft: <https://github.com/hellraicer/RayCraft> · Diese Seite stammt aus der Doku des Originals DragonFruit; Download-, Support- und Spendenadressen gehören zum Original, nicht zu RayCraft.

For most users, the easiest way to get started is installing a prebuilt release.

**Need help getting set up? [Open an issue](https://github.com/hellraicer/RayCraft/issues).**

## Install prebuilt releases (recommended)

DragonFruit publishes desktop installers/packages for both:

- **Stable releases**
- **Pre-releases**

Build formats currently offered:

- **Windows:** `.exe` (NSIS installer)
- **macOS:** `.dmg`
- **Linux:** `.flatpak`

Download page:

- https://github.com/Open-Resin-Alliance/DragonFruit/releases

> [!NOTE]
> For general usage, prefer stable releases. Use pre-releases if you want earlier fixes/features.

If you want to build the latest bleeding-edge version instead, follow [Building from Source](building-from-source.md).

## Optional: plugin submodules

Some plugin integrations are maintained as submodules under `plugins/`.
If they are missing locally, generation/build still proceeds with available plugins, but missing integrations are skipped.

![Installation placeholder](../assets/placeholders/installation-terminal.png)

> Screenshot placeholder: terminal with dependencies installed and dev runtime starting successfully.
