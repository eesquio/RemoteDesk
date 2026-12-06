#include "viewer_texture.h"

#include <flutter/method_channel.h>
#include <flutter/standard_method_codec.h>
#include <flutter_plugin_registrar.h>
#include <flutter_texture_registrar.h>
#include <windows.h>

#include <cstdint>
#include <map>
#include <memory>
#include <optional>

namespace {

// Espelho de `RdFrame` em core/rd-ffi/src/texture.rs.
struct RdFrame {
  const uint8_t* data;
  uint32_t width;
  uint32_t height;
  const void* handle;
};

using AcquireFn = bool (*)(uint64_t, RdFrame*);
using ReleaseFn = void (*)(const void*);
using FrameCallback = void (*)(void*);
using SetCallbackFn = bool (*)(uint64_t, FrameCallback, void*);

struct RustApi {
  AcquireFn acquire = nullptr;
  ReleaseFn release = nullptr;
  SetCallbackFn set_callback = nullptr;

  bool Load() {
    if (acquire && release && set_callback) return true;
    HMODULE m = GetModuleHandleW(L"rust_lib_remotedesk.dll");
    if (!m) m = LoadLibraryW(L"rust_lib_remotedesk.dll");
    if (!m) return false;
    acquire = reinterpret_cast<AcquireFn>(
        GetProcAddress(m, "rd_viewer_acquire_frame"));
    release = reinterpret_cast<ReleaseFn>(
        GetProcAddress(m, "rd_viewer_release_frame"));
    set_callback = reinterpret_cast<SetCallbackFn>(
        GetProcAddress(m, "rd_viewer_set_frame_callback"));
    return acquire && release && set_callback;
  }
};

RustApi g_api;

class ViewerTexture {
 public:
  ViewerTexture(FlutterDesktopTextureRegistrarRef registrar, uint64_t viewer_id)
      : registrar_(registrar), viewer_id_(viewer_id) {
    FlutterDesktopTextureInfo info = {};
    info.type = kFlutterDesktopPixelBufferTexture;
    info.pixel_buffer_config.callback = &ViewerTexture::CopyPixelBuffer;
    info.pixel_buffer_config.user_data = this;
    id_ = FlutterDesktopTextureRegistrarRegisterExternalTexture(registrar_,
                                                                &info);
    g_api.set_callback(viewer_id_, &ViewerTexture::OnFrame, this);
  }

  int64_t id() const { return id_; }

  // Para de receber avisos e remove a textura; `this` é apagado depois que
  // o Flutter confirmar a remoção.
  void Dispose() {
    g_api.set_callback(viewer_id_, nullptr, nullptr);
    FlutterDesktopTextureRegistrarUnregisterExternalTexture(
        registrar_, id_,
        [](void* user_data) { delete static_cast<ViewerTexture*>(user_data); },
        this);
  }

 private:
  static void OnFrame(void* ctx) {
    auto* self = static_cast<ViewerTexture*>(ctx);
    FlutterDesktopTextureRegistrarMarkExternalTextureFrameAvailable(
        self->registrar_, self->id_);
  }

  static const FlutterDesktopPixelBuffer* CopyPixelBuffer(size_t, size_t,
                                                          void* user_data) {
    auto* self = static_cast<ViewerTexture*>(user_data);
    RdFrame f{};
    if (!g_api.acquire(self->viewer_id_, &f)) return nullptr;
    self->buffer_.buffer = f.data;
    self->buffer_.width = f.width;
    self->buffer_.height = f.height;
    self->buffer_.release_callback = [](void* ctx) { g_api.release(ctx); };
    self->buffer_.release_context = const_cast<void*>(f.handle);
    return &self->buffer_;
  }

  FlutterDesktopTextureRegistrarRef registrar_;
  uint64_t viewer_id_;
  int64_t id_ = -1;
  FlutterDesktopPixelBuffer buffer_{};
};

std::optional<int64_t> GetInt(const flutter::EncodableMap& args,
                              const char* key) {
  auto it = args.find(flutter::EncodableValue(key));
  if (it == args.end()) return std::nullopt;
  if (auto v = std::get_if<int32_t>(&it->second)) return *v;
  if (auto v = std::get_if<int64_t>(&it->second)) return *v;
  return std::nullopt;
}

}  // namespace

void RegisterViewerTexture(flutter::FlutterEngine* engine) {
  FlutterDesktopTextureRegistrarRef texture_registrar =
      FlutterDesktopRegistrarGetTextureRegistrar(
          engine->GetRegistrarForPlugin("RemoteDeskViewerTexture"));
  auto channel =
      std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
          engine->messenger(), "remotedesk/texture",
          &flutter::StandardMethodCodec::GetInstance());
  auto textures = std::make_shared<std::map<int64_t, ViewerTexture*>>();

  channel->SetMethodCallHandler(
      [textures, texture_registrar](
          const flutter::MethodCall<flutter::EncodableValue>& call,
          std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>>
              result) {
        const auto* args =
            std::get_if<flutter::EncodableMap>(call.arguments());
        if (!args) {
          result->Error("args", "Argumentos ausentes");
          return;
        }
        if (call.method_name() == "create") {
          auto viewer_id = GetInt(*args, "viewerId");
          if (!viewer_id) {
            result->Error("args", "viewerId ausente");
            return;
          }
          if (!g_api.Load()) {
            result->Error("rust", "Biblioteca do nucleo indisponivel");
            return;
          }
          auto* tex = new ViewerTexture(texture_registrar,
                                        static_cast<uint64_t>(*viewer_id));
          (*textures)[tex->id()] = tex;
          result->Success(flutter::EncodableValue(tex->id()));
        } else if (call.method_name() == "dispose") {
          auto texture_id = GetInt(*args, "textureId");
          if (texture_id) {
            auto it = textures->find(*texture_id);
            if (it != textures->end()) {
              it->second->Dispose();
              textures->erase(it);
            }
          }
          result->Success();
        } else {
          result->NotImplemented();
        }
      });
  // O canal precisa viver enquanto o aplicativo estiver aberto.
  channel.release();
}
