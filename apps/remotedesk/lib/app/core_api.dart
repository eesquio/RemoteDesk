import 'dart:io';

import 'package:path_provider/path_provider.dart';

import '../src/rust/api/app.dart' as rust;
import '../src/rust/api/client.dart' as client;
import '../src/rust/api/host.dart' as host;

export '../src/rust/api/app.dart'
    show DeviceInfo, KnownHostView, AuthorizedDeviceView;
export '../src/rust/api/client.dart'
    show
        DiscoveredHostView,
        MonitorView,
        ViewerEvent,
        ViewerEventKind,
        ViewerStats;
export '../src/rust/api/host.dart'
    show HostStatus, HostUiEvent, HostUiEventKind, PairingInfo, SessionView;

/// Acesso ao núcleo Rust. A interface depende desta abstração para poder
/// ser testada sem a biblioteca nativa.
abstract class CoreApi {
  Future<rust.DeviceInfo> init();
  Future<List<rust.KnownHostView>> knownHosts();
  Future<List<rust.AuthorizedDeviceView>> authorizedDevices();
  Future<bool> revokeDevice(String id);

  // Host ("Meu Computador").
  Stream<host.HostUiEvent> hostEvents();
  Future<host.HostStatus> hostStatus();
  Future<host.HostStatus> hostStart();
  Future<host.HostStatus> hostStop();
  Future<host.PairingInfo> startPairing();
  Future<void> cancelPairing();
  Future<bool> respondApproval(BigInt requestId, bool approve);
  Future<bool> disconnectSession(String sessionId);

  // Cliente ("Meus Computadores").
  Future<void> startDiscovery();
  Future<List<client.DiscoveredHostView>> discoveredHosts();
  Future<rust.KnownHostView> pairComputer(String address, String code);
  Future<bool> removeKnownHost(String id);
}

class RustCoreApi implements CoreApi {
  /// Pasta de dados. No Windows é a mesma usada pela ferramenta
  /// `remotedesk-cli` (%LOCALAPPDATA%\RemoteDesk).
  static Future<String> dataDir() async {
    if (Platform.isWindows) {
      final base = Platform.environment['LOCALAPPDATA'];
      if (base != null && base.isNotEmpty) {
        return '$base${Platform.pathSeparator}RemoteDesk';
      }
    }
    final dir = await getApplicationSupportDirectory();
    return dir.path;
  }

  @override
  Future<rust.DeviceInfo> init() async =>
      rust.initCore(dataDir: await dataDir());

  @override
  Future<List<rust.KnownHostView>> knownHosts() => rust.listKnownHosts();

  @override
  Future<List<rust.AuthorizedDeviceView>> authorizedDevices() =>
      rust.listAuthorizedDevices();

  @override
  Future<bool> revokeDevice(String id) => rust.revokeDevice(id: id);

  @override
  Stream<host.HostUiEvent> hostEvents() => host.hostEvents();

  @override
  Future<host.HostStatus> hostStatus() => host.hostStatus();

  @override
  Future<host.HostStatus> hostStart() => host.hostStart();

  @override
  Future<host.HostStatus> hostStop() => host.hostStop();

  @override
  Future<host.PairingInfo> startPairing() => host.hostStartPairing();

  @override
  Future<void> cancelPairing() => host.hostCancelPairing();

  @override
  Future<bool> respondApproval(BigInt requestId, bool approve) =>
      host.hostRespondApproval(requestId: requestId, approve: approve);

  @override
  Future<bool> disconnectSession(String sessionId) =>
      host.hostDisconnectSession(sessionId: sessionId);

  @override
  Future<void> startDiscovery() => client.startDiscovery();

  @override
  Future<List<client.DiscoveredHostView>> discoveredHosts() =>
      client.discoveredHosts();

  @override
  Future<rust.KnownHostView> pairComputer(String address, String code) =>
      client.clientPair(address: address, code: code);

  @override
  Future<bool> removeKnownHost(String id) => client.removeKnownHost(id: id);
}
