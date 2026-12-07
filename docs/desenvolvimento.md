# Ambiente de desenvolvimento

| Ferramenta | Versão usada | Observação |
|---|---|---|
| Rust (MSVC) | 1.100 | `rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android` |
| Visual Studio Build Tools 2022 | 17.14 | Carga "Desenvolvimento para desktop com C++" |
| Flutter | 3.50.0 (Dart 3.14) | Instalado em `D:\dev\flutter` |
| flutter_rust_bridge_codegen | 2.13.0 | `cargo install flutter_rust_bridge_codegen --version 2.13.0` |
| Android SDK | platform 35, build-tools 35 | `%LOCALAPPDATA%\Android\Sdk` |
| Android NDK | 28.2.13676358 | Versão padrão do Flutter 3.50 |
| JDK | 17 | |
| Inno Setup | 6 | Para o instalador (Etapa 9) |

**Windows: ative o Modo de Desenvolvedor** (Configurações → Sistema → Para
desenvolvedores). O Flutter precisa dele para criar links simbólicos de plugins.

## Comandos

```powershell
# Núcleo
cargo test --workspace
cargo build -p rd-cli --release        # target\release\remotedesk-cli.exe

# Regenerar a ponte Rust↔Dart após alterar core/rd-ffi/src/api
cd apps/remotedesk
flutter_rust_bridge_codegen generate

# Interface
flutter analyze
flutter test
flutter run -d windows
flutter build windows --release
flutter build apk --release
```

## Dois dispositivos no mesmo computador (teste)

```powershell
remotedesk-cli --data-dir C:\temp\hostA --name Host host --bind 127.0.0.1 --pair
remotedesk-cli --data-dir C:\temp\cliB --name Cliente pair 127.0.0.1 <código>
remotedesk-cli --data-dir C:\temp\cliB connect Host
```

Variável `REMOTEDESK_LOG=debug` ativa logs detalhados.

## Gerar os arquivos de distribuição

```powershell
$env:FLUTTER_HOME = "C:\caminho\do\flutter"
.\scripts\build-release.ps1      # saída em dist\release
```

Publicação: `gh release create vX.Y.Z dist/release/* --notes-file scripts/notas-release.md`.
