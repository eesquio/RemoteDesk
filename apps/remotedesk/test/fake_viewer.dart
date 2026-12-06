import 'dart:async';

import 'package:remotedesk/app/core_api.dart';
import 'package:remotedesk/app/viewer_backend.dart';

ViewerEvent viewerEvent(
  ViewerEventKind kind, {
  String message = '',
  bool canView = true,
  bool canControl = true,
  List<MonitorView> monitors = const [],
  int monitorId = 0,
  int width = 0,
  int height = 0,
  String encoder = '',
}) =>
    ViewerEvent(
      kind: kind,
      message: message,
      hostName: 'PC do Pai',
      canView: canView,
      canControl: canControl,
      monitors: monitors,
      monitorId: monitorId,
      width: width,
      height: height,
      encoder: encoder,
    );

/// Visualizador simulado: registra chamadas e permite emitir eventos.
class FakeViewerBackend implements ViewerBackend {
  final events$ = StreamController<ViewerEvent>.broadcast();
  final calls = <String>[];
  final keys = <(int, bool)>[];
  final vks = <(int, bool)>[];
  final moves = <(double, double)>[];
  final buttons = <(int, bool)>[];
  int? createdTexture;
  bool connectThrows = false;

  @override
  Future<BigInt> open(String hostId) async {
    calls.add('open:$hostId');
    return BigInt.one;
  }

  @override
  Stream<ViewerEvent> events(BigInt viewerId) => events$.stream;

  @override
  Future<void> connect(BigInt viewerId) async {
    calls.add('connect');
    if (connectThrows) throw Exception('Computador não respondeu');
  }

  @override
  Future<void> selectMonitor(BigInt viewerId, int monitorId) async =>
      calls.add('monitor:$monitorId');

  @override
  Future<void> disconnect(BigInt viewerId) async => calls.add('disconnect');

  @override
  Future<int?> createTexture(BigInt viewerId) async {
    calls.add('texture');
    return createdTexture = 7;
  }

  @override
  Future<void> disposeTexture(int textureId) async =>
      calls.add('disposeTexture:$textureId');

  @override
  void mouseMove(BigInt viewerId, double x, double y) => moves.add((x, y));

  @override
  void mouseButton(BigInt viewerId, int button, bool down) =>
      buttons.add((button, down));

  @override
  void mouseWheel(BigInt viewerId, int dx, int dy) => calls.add('wheel:$dy');

  @override
  void key(BigInt viewerId, int usage, bool down) => keys.add((usage, down));

  @override
  void vk(BigInt viewerId, int vk, bool down) => vks.add((vk, down));

  @override
  void releaseAll(BigInt viewerId) => calls.add('releaseAll');

  @override
  ViewerStats stats(BigInt viewerId) => const ViewerStats(
        fps: 30,
        kbps: 8000,
        width: 1920,
        height: 1080,
        decodeMs: 3,
        encoder: 'NVIDIA H.264 Encoder MFT (hardware)',
        cursorVisible: false,
        cursorX: 0,
        cursorY: 0,
      );

  @override
  Future<void> setFullscreen(bool enable) async =>
      calls.add('fullscreen:$enable');
}
