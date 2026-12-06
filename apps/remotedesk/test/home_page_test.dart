import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:remotedesk/app/core_api.dart';
import 'package:remotedesk/app/format.dart';
import 'package:remotedesk/app/home_page.dart';
import 'package:remotedesk/app/theme.dart';

import 'fake_viewer.dart';

HostUiEvent event(
  HostUiEventKind kind, {
  int id = 0,
  String device = 'Tablet da Sala',
  List<String> permissions = const ['Visualizar tela'],
  int timeout = 30,
  SessionView? session,
}) =>
    HostUiEvent(
      kind: kind,
      requestId: BigInt.from(id),
      deviceName: device,
      deviceId: 'AAAA-BBBB-CCCC-DDDD',
      platform: 'Android',
      remote: '192.168.0.20:50000',
      permissions: permissions,
      timeoutSecs: timeout,
      reason: '',
      session: session,
    );

const session = SessionView(
  sessionId: 'abc',
  deviceName: 'Tablet da Sala',
  deviceId: 'AAAA-BBBB-CCCC-DDDD',
  platform: 'Android',
  remote: '192.168.0.20:50000',
  permissions: ['Visualizar tela', 'Controlar mouse e teclado'],
  canControl: true,
  unattended: false,
  startedAt: 1700000000,
);

class FakeCoreApi implements CoreApi {
  FakeCoreApi({this.fail = false});

  final bool fail;
  final revoked = <String>[];
  final approvals = <(BigInt, bool)>[];
  final disconnected = <String>[];
  final events = StreamController<HostUiEvent>.broadcast();
  bool running = false;
  bool enabledSetting = false;
  bool pairingCancelled = false;
  List<SessionView> sessions = [];
  var devices = <AuthorizedDeviceView>[
    const AuthorizedDeviceView(
      id: 'AAAA-BBBB-CCCC-DDDD',
      name: 'Tablet da Sala',
      platform: 'Android',
      viewScreen: true,
      controlInput: true,
      sendFiles: false,
      receiveFiles: false,
      unattended: false,
      lastConnectedAt: null,
    ),
  ];

  HostStatus get _status => HostStatus(
        running: running,
        enabledSetting: enabledSetting,
        port: 47820,
        addresses: running ? ['192.168.0.10:47820'] : [],
        sessions: sessions,
        pairingActive: false,
        screenSharing: true,
      );

  @override
  Future<DeviceInfo> init() async {
    if (fail) throw Exception('falha simulada');
    return const DeviceInfo(
      name: 'MEU-PC',
      deviceId: 'K7QD-2MXA-P4RT-9ZLE',
      platform: 'Windows',
      dataDir: r'C:\dados',
      version: '0.2.0',
    );
  }

  @override
  Future<List<KnownHostView>> knownHosts() async => hosts;

  @override
  Future<List<AuthorizedDeviceView>> authorizedDevices() async => devices;

  @override
  Future<bool> revokeDevice(String id) async {
    revoked.add(id);
    devices = devices.where((d) => d.id != id).toList();
    return true;
  }

  @override
  Stream<HostUiEvent> hostEvents() => events.stream;

  @override
  Future<HostStatus> hostStatus() async => _status;

  @override
  Future<HostStatus> hostStart() async {
    running = true;
    enabledSetting = true;
    return _status;
  }

  @override
  Future<HostStatus> hostStop() async {
    running = false;
    enabledSetting = false;
    return _status;
  }

  @override
  Future<PairingInfo> startPairing() async => const PairingInfo(
        code: '1234-5678',
        expiresInSecs: 300,
        addresses: ['192.168.0.10:47820'],
      );

  @override
  Future<void> cancelPairing() async => pairingCancelled = true;

  @override
  Future<bool> respondApproval(BigInt requestId, bool approve) async {
    approvals.add((requestId, approve));
    return true;
  }

  @override
  Future<bool> disconnectSession(String sessionId) async {
    disconnected.add(sessionId);
    sessions = [];
    return true;
  }

  final paired = <(String, String)>[];
  String? pairError;
  List<KnownHostView> hosts = const [
    KnownHostView(
      id: 'XN4L-IA2T-V633-FVGD',
      name: 'PC do Pai',
      platform: 'Windows',
      addresses: ['192.168.0.10:47820'],
      lastConnectedAt: 1700000000,
      online: true,
    ),
  ];
  final removedHosts = <String>[];

  @override
  Future<void> startDiscovery() async {}

  @override
  Future<List<DiscoveredHostView>> discoveredHosts() async => const [
        DiscoveredHostView(
          name: 'NOTEBOOK',
          id: 'QQQQ-WWWW-EEEE-RRRR',
          address: '192.168.0.55:47820',
          known: false,
          compatible: true,
          isSelf: false,
        ),
      ];

  @override
  Future<KnownHostView> pairComputer(String address, String code) async {
    if (pairError != null) throw Exception(pairError);
    paired.add((address, code));
    final h = KnownHostView(
      id: 'QQQQ-WWWW-EEEE-RRRR',
      name: 'NOTEBOOK',
      platform: 'Windows',
      addresses: [address],
      lastConnectedAt: null,
      online: true,
    );
    hosts = [...hosts, h];
    return h;
  }

  @override
  Future<bool> removeKnownHost(String id) async {
    removedHosts.add(id);
    hosts = hosts.where((h) => h.id != id).toList();
    return true;
  }
}

Widget app(CoreApi api, {Size size = const Size(1280, 900)}) {
  return MediaQuery(
    data: MediaQueryData(size: size),
    child: MaterialApp(
        theme: buildTheme(), home: HomePage(api: api, viewer: FakeViewerBackend())),
  );
}

Future<void> settle(WidgetTester tester) async {
  for (var i = 0; i < 5; i++) {
    await tester.pump(const Duration(milliseconds: 50));
  }
}

void main() {
  setUp(() {});

  testWidgets('mostra identidade, computadores e dispositivos', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 900));
    await tester.pumpWidget(app(FakeCoreApi()));
    await tester.pumpAndSettle();

    expect(find.text('Meu Computador'), findsOneWidget);
    expect(find.text('MEU-PC'), findsOneWidget);
    expect(find.text('K7QD-2MXA-P4RT-9ZLE'), findsOneWidget);
    expect(find.text('PC do Pai'), findsOneWidget);
    expect(find.text('Tablet da Sala'), findsOneWidget);
    expect(find.text('Acesso remoto'), findsOneWidget);
    expect(find.textContaining('Desativado'), findsOneWidget);
  });

  testWidgets('ativar acesso remoto mostra endereços e permite adicionar dispositivo',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 900));
    final api = FakeCoreApi();
    await tester.pumpWidget(app(api));
    await tester.pumpAndSettle();

    await tester.tap(find.byType(Switch));
    await tester.pumpAndSettle();
    expect(api.running, isTrue);
    expect(find.text('192.168.0.10:47820'), findsOneWidget);

    await tester.tap(find.text('Adicionar dispositivo'));
    await settle(tester);
    expect(find.text('1234-5678'), findsOneWidget);

    // O outro dispositivo conclui o pareamento: o diálogo fecha.
    api.events.add(event(HostUiEventKind.devicePaired, device: 'Notebook'));
    await settle(tester);
    expect(find.text('1234-5678'), findsNothing);
    expect(api.pairingCancelled, isFalse);
  });

  testWidgets('fechar o pareamento cancela o código', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 900));
    final api = FakeCoreApi()..running = true;
    await tester.pumpWidget(app(api));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Adicionar dispositivo'));
    await settle(tester);
    await tester.tap(find.text('Fechar'));
    await settle(tester);
    expect(api.pairingCancelled, isTrue);
  });

  testWidgets('reativa automaticamente se o usuário deixou ativado', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 900));
    final api = FakeCoreApi()..enabledSetting = true;
    await tester.pumpWidget(app(api));
    await tester.pumpAndSettle();
    expect(api.running, isTrue);
  });

  testWidgets('pedido de acesso: Permitir envia aprovação', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 900));
    final api = FakeCoreApi()..running = true;
    await tester.pumpWidget(app(api));
    await tester.pumpAndSettle();

    api.events.add(event(HostUiEventKind.approvalRequested,
        id: 7, permissions: ['Visualizar tela', 'Controlar mouse e teclado']));
    await settle(tester);
    expect(find.text('Solicitação de acesso remoto'), findsOneWidget);
    expect(find.text('Controlar mouse e teclado'), findsOneWidget);

    await tester.tap(find.text('Permitir'));
    await settle(tester);
    expect(api.approvals, [(BigInt.from(7), true)]);
  });

  testWidgets('pedido de acesso: Recusar e expiração negam', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 900));
    final api = FakeCoreApi()..running = true;
    await tester.pumpWidget(app(api));
    await tester.pumpAndSettle();

    api.events.add(event(HostUiEventKind.approvalRequested, id: 1));
    await settle(tester);
    await tester.tap(find.text('Recusar'));
    await settle(tester);

    api.events.add(event(HostUiEventKind.approvalRequested, id: 2, timeout: 2));
    await settle(tester);
    expect(find.text('Solicitação de acesso remoto'), findsOneWidget);
    await tester.pump(const Duration(seconds: 3));
    await settle(tester);
    expect(find.text('Solicitação de acesso remoto'), findsNothing);
    expect(api.approvals, [(BigInt.from(1), false), (BigInt.from(2), false)]);
  });

  testWidgets('sessão ativa mostra indicador e permite encerrar', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 900));
    final api = FakeCoreApi()
      ..running = true
      ..sessions = [session];
    await tester.pumpWidget(app(api));
    await tester.pumpAndSettle();
    expect(find.text('Sessão remota ativa neste computador'), findsOneWidget);
    expect(find.textContaining('visualizando e controlando'), findsOneWidget);

    await tester.tap(find.text('Encerrar'));
    await tester.pumpAndSettle();
    expect(api.disconnected, ['abc']);
    expect(find.text('Sessão remota ativa neste computador'), findsNothing);
  });

  testWidgets('revogar pede confirmação e remove o dispositivo', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 900));
    final api = FakeCoreApi();
    await tester.pumpWidget(app(api));
    await tester.pumpAndSettle();

    await tester.tap(find.text('Revogar'));
    await tester.pumpAndSettle();
    expect(find.text('Revogar acesso?'), findsOneWidget);
    await tester.tap(find.text('Cancelar'));
    await tester.pumpAndSettle();
    expect(api.revoked, isEmpty);

    await tester.tap(find.text('Revogar'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Revogar'));
    await tester.pumpAndSettle();
    expect(api.revoked, ['AAAA-BBBB-CCCC-DDDD']);
    expect(find.text('Tablet da Sala'), findsNothing);
  });

  testWidgets('layout de smartphone sem estouro, com sessão ativa', (tester) async {
    await tester.binding.setSurfaceSize(const Size(360, 780));
    final api = FakeCoreApi()
      ..running = true
      ..sessions = [session];
    await tester.pumpWidget(app(api, size: const Size(360, 780)));
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(find.text('Meu Computador'), findsOneWidget);
  });

  testWidgets('exibe erro de inicialização com opção de tentar novamente',
      (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 900));
    await tester.pumpWidget(app(FakeCoreApi(fail: true)));
    await tester.pumpAndSettle();
    expect(find.text('Não foi possível iniciar o RemoteDesk'), findsOneWidget);
    expect(find.text('Tentar novamente'), findsOneWidget);
  });

  testWidgets('adicionar computador usando um encontrado na rede', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 900));
    final api = FakeCoreApi();
    await tester.pumpWidget(app(api));
    await tester.pumpAndSettle();
    expect(find.text('Disponível na rede local'), findsOneWidget);

    await tester.tap(find.widgetWithText(TextButton, 'Adicionar'));
    await settle(tester);
    expect(find.text('NOTEBOOK'), findsOneWidget);
    await tester.tap(find.text('NOTEBOOK'));
    await settle(tester);
    await tester.enterText(find.widgetWithText(TextField, 'Código de pareamento'), '1234-5678');
    await tester.tap(find.text('Cadastrar'));
    await settle(tester);
    expect(api.paired, [('192.168.0.55:47820', '1234-5678')]);
    await tester.pump(const Duration(seconds: 3));
    await settle(tester);
    expect(find.text('Conectar'), findsNWidgets(2));
  });

  testWidgets('código errado mostra o erro no diálogo', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 900));
    final api = FakeCoreApi()..pairError = 'Código de pareamento incorreto ou expirado.';
    await tester.pumpWidget(app(api));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(TextButton, 'Adicionar'));
    await settle(tester);
    await tester.enterText(find.widgetWithText(TextField, 'Endereço'), '192.168.0.55');
    await tester.enterText(find.widgetWithText(TextField, 'Código de pareamento'), '0000-0000');
    await tester.tap(find.text('Cadastrar'));
    await settle(tester);
    expect(find.textContaining('incorreto'), findsOneWidget);
    expect(find.text('Adicionar computador'), findsOneWidget);
  });

  testWidgets('remover computador pede confirmação', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 900));
    final api = FakeCoreApi();
    await tester.pumpWidget(app(api));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Opções'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Remover da lista'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Remover'));
    await tester.pumpAndSettle();
    expect(api.removedHosts, ['XN4L-IA2T-V633-FVGD']);
    expect(find.text('PC do Pai'), findsNothing);
  });

  test('formatUnix', () {
    expect(formatUnix(null), 'Nunca');
    expect(formatUnix(0).length, 16);
  });
}
