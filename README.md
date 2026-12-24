# DixeoLauncher-RUST

Réplica ligera de **DixeoLauncher** construida en **Rust + Tauri v2** para el evento **Las Escondidas Simbólicas** (Minecraft `1.21.4` + Fabric).

## Características
- Interfaz ligera sin bordes y transparente (`1060×640`) usando WebView2 del sistema.
- Sincronización automática del modpack desde GitHub Releases con verificación **SHA-256**.
- Descarga automática de **Java 21** portable (Adoptium Temurin) con fallback a Java 21 del sistema.
- Descarga paralela de librerías y assets oficiales de Mojang y Fabric Loader.
- Estado en vivo del servidor (Minecraft Server List Ping).
- Avatar dinámico del jugador con fallback pixel-art.
- Configuración compartida en `%APPDATA%\.dixeolauncher\launcher_config.json`.
- Sonidos de interfaz y pantalla splash de inicio.

## Desarrollo
```powershell
cd src-tauri
cargo run
```

## Compilar Release
```powershell
cd src-tauri
cargo build --release --features tauri/custom-protocol
```
El binario se genera en `src-tauri/target/release/dixeo-launcher.exe`.
