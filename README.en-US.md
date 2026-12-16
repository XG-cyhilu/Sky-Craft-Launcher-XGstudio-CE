# SCLCE · Sky Craft Launcher Community Edition

**SCLCE** is a minimalist launcher built with **Tauri 2 + Rust + React + Vite**, Windows only.

## Design Philosophy

> Minimal · Agile

## Features

1. Manage saves and resource packs for instances
2. In-depth server management with multi-server support
3. Agile window — resizes dynamically with the interface
4. Mouse-follow effect for a more organic window feel (can be disabled)
5. One-click switch between official and mirror sources
6. One-click mod downloads with automatic dependency resolution
7. Microsoft account sign-in (device code flow + built-in web flow)

## Acknowledgements

- [Tauri](https://tauri.app/), [React](https://react.dev/), [Vite](https://vite.dev/)
- [Fabric](https://fabricmc.net/), [Forge](https://files.minecraftforge.net/), [NeoForge](https://neoforged.net/), [Quilt](https://quiltmc.org/)
- [Modrinth](https://modrinth.com/) for its API and content
- [BMCLAPI](https://bmclapi2.bangbang93.com/) mirror
- [Azul Zulu](https://www.azul.com/downloads/), [Adoptium](https://adoptium.net/) for Java runtimes
- And all open-source projects and contributors this project depends on

## Development

Requirements: **Rust (MSVC) + Node.js + WebView2**, Windows 10/11 only.

```bash
git clone https://github.com/XG-cyhilu/Sky-Craft-Launcher-XGstudio-CE.git
cd Sky-Craft-Launcher-XGstudio-CE
npm install        # frontend dependencies
npm run dev        # frontend HMR (Vite, port 5188)
```

Backend (Tauri / Rust, under `app/backend`):

```bash
cd app/backend
cargo tauri dev    # development
cargo tauri build  # build NSIS installer
```

### Project Layout

```
app/
├── backend/    # Tauri 2 + Rust (services / platform / commands layers)
└── frontend/   # React + TypeScript (main / renderer / services)
```

## Gallery

<img width="300" height="225" alt="image" src="https://github.com/user-attachments/assets/e85a5e2f-4b27-4ca8-90a7-3a798e0657eb" />
<img width="300" height="192" alt="image" src="https://github.com/user-attachments/assets/ed3754d4-2c0e-4cbf-a718-2143984faa38" />
<img width="300" height="242" alt="image" src="https://github.com/user-attachments/assets/3cec3a44-1d5b-4d6b-8b3c-c5a2822ae77c" />
<img width="300" height="240" alt="image" src="https://github.com/user-attachments/assets/4681c592-6046-41b5-8063-05ccccc2fc55" />
<img width="300" height="200" alt="image" src="https://github.com/user-attachments/assets/b1cc1bb8-7fbe-4af7-b83f-58a8e308a95e" />

## Copyright & License

| Project | Copyright | License |
| --- | --- | --- |
| SCLCE | Copyright © 2026 XG STUDIO | GNU GPLv3.0 |
| SCL | Copyright © 2026 OMS Work! | MIT |

## Disclaimer

Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.

**NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**
