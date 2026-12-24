# DixeoLauncher-RUST

Lanzador ligero de código abierto de **DixeoLauncher** construido en **Rust + Tauri v2** para **Las Escondidas Simbólicas** (Minecraft `1.21.4` + Fabric).

Repositorio original (Java/JavaFX): [Matyalexiss/DixeoLauncher](https://github.com/Matyalexiss/DixeoLauncher)

## Características
- Interfaz ligera sin bordes y transparente (`1060×640`) usando WebView2 del sistema.
- Sincronización automática del modpack desde GitHub Releases con verificación **SHA-256**.
- Descarga automática de **Java 21** portable (Adoptium Temurin) con fallback a Java 21 del sistema.
- Descarga paralela de librerías y assets oficiales de Mojang y Fabric Loader.
- Estado en vivo del servidor (Minecraft Server List Ping).
- Avatar dinámico del jugador con fallback pixel-art.
- Configuración compartida en `%APPDATA%\.dixeolauncher\launcher_config.json`.
- Sonidos de interfaz y pantalla splash de inicio.

## Firma de código (Code Signing)
Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

## Licencia
Este proyecto está licenciado bajo la licencia [MIT](LICENSE).
