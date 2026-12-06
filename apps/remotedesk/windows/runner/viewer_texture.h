#ifndef RUNNER_VIEWER_TEXTURE_H_
#define RUNNER_VIEWER_TEXTURE_H_

#include <flutter/flutter_engine.h>

// Registra o canal "remotedesk/texture", que cria texturas do Flutter
// alimentadas pelos quadros RGBA decodificados no núcleo Rust
// (funções rd_viewer_* exportadas por rust_lib_remotedesk.dll).
// Usa a API C de texturas do Flutter (flutter_windows.dll).
void RegisterViewerTexture(flutter::FlutterEngine* engine);

#endif  // RUNNER_VIEWER_TEXTURE_H_
