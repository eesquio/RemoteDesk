import 'package:flutter/services.dart';

import '../src/rust/api/client.dart' as client;

/// Operações do visualizador. Abstração para permitir testes sem a
/// biblioteca nativa.
abstract class ViewerBackend {
  Future<BigInt> open(String hostId);
  Stream<client.ViewerEvent> events(BigInt viewerId);
  Future<void> connect(BigInt viewerId);
  Future<void> selectMonitor(BigInt viewerId, int monitorId);
  Future<void> disconnect(BigInt viewerId);

  /// Cria a textura do Flutter alimentada pelos quadros do visualizador.
  Future<int?> createTexture(BigInt viewerId);
  Future<void> disposeTexture(int textureId);

  void mouseMove(BigInt viewerId, double x, double y);
  void mouseButton(BigInt viewerId, int button, bool down);
  void mouseWheel(BigInt viewerId, int dx, int dy);
  void key(BigInt viewerId, int usage, bool down);
  void vk(BigInt viewerId, int vk, bool down);
  void releaseAll(BigInt viewerId);
  client.ViewerStats stats(BigInt viewerId);
  Future<void> setFullscreen(bool enable);
}

class RustViewerBackend implements ViewerBackend {
  static const _texture = MethodChannel('remotedesk/texture');

  @override
  Future<BigInt> open(String hostId) => client.viewerOpen(hostId: hostId);

  @override
  Stream<client.ViewerEvent> events(BigInt viewerId) =>
      client.viewerEvents(viewerId: viewerId);

  @override
  Future<void> connect(BigInt viewerId) =>
      client.viewerConnect(viewerId: viewerId);

  @override
  Future<void> selectMonitor(BigInt viewerId, int monitorId) =>
      client.viewerSelectMonitor(viewerId: viewerId, monitorId: monitorId);

  @override
  Future<void> disconnect(BigInt viewerId) =>
      client.viewerDisconnect(viewerId: viewerId);

  @override
  Future<int?> createTexture(BigInt viewerId) => _texture
      .invokeMethod<int>('create', {'viewerId': viewerId.toInt()});

  @override
  Future<void> disposeTexture(int textureId) =>
      _texture.invokeMethod('dispose', {'textureId': textureId});

  @override
  void mouseMove(BigInt viewerId, double x, double y) =>
      client.viewerMouseMove(viewerId: viewerId, x: x, y: y);

  @override
  void mouseButton(BigInt viewerId, int button, bool down) =>
      client.viewerMouseButton(viewerId: viewerId, button: button, down: down);

  @override
  void mouseWheel(BigInt viewerId, int dx, int dy) =>
      client.viewerMouseWheel(viewerId: viewerId, deltaX: dx, deltaY: dy);

  @override
  void key(BigInt viewerId, int usage, bool down) =>
      client.viewerKey(viewerId: viewerId, usage: usage, down: down);

  @override
  void vk(BigInt viewerId, int vk, bool down) =>
      client.viewerVk(viewerId: viewerId, vk: vk, down: down);

  @override
  void releaseAll(BigInt viewerId) =>
      client.viewerReleaseAll(viewerId: viewerId);

  @override
  client.ViewerStats stats(BigInt viewerId) =>
      client.viewerStats(viewerId: viewerId);

  @override
  Future<void> setFullscreen(bool enable) =>
      client.setWindowFullscreen(enable: enable);
}
