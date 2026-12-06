import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:remotedesk/app/core_api.dart';
import 'package:remotedesk/app/theme.dart';
import 'package:remotedesk/app/viewer_page.dart';

import 'fake_viewer.dart';

const monitors = [
  MonitorView(id: 1, name: 'Gigabyte M32Q', x: 0, y: 0, width: 1920, height: 1080, primary: true),
  MonitorView(id: 2, name: 'M27Q', x: 1920, y: 0, width: 1920, height: 1080, primary: false),
];

Widget app(FakeViewerBackend b) => MaterialApp(
      theme: buildTheme(),
      home: Navigator(
        onGenerateRoute: (_) => MaterialPageRoute(
          builder: (_) => ViewerPage(backend: b, hostId: 'ID', hostName: 'PC do Pai'),
        ),
      ),
    );

Future<void> pumpN(WidgetTester t, [int n = 5]) async {
  for (var i = 0; i < n; i++) {
    await t.pump(const Duration(milliseconds: 50));
  }
}

Future<void> connectWithVideo(WidgetTester tester, FakeViewerBackend b,
    {bool canControl = true}) async {
  await tester.pumpWidget(app(b));
  await pumpN(tester);
  b.events$.add(viewerEvent(ViewerEventKind.connected, canControl: canControl));
  b.events$.add(viewerEvent(ViewerEventKind.monitors, monitors: monitors));
  b.events$.add(viewerEvent(ViewerEventKind.videoStarted,
      monitorId: 1, width: 1920, height: 1080, encoder: 'NVENC'));
  await pumpN(tester, 10);
}

void main() {
  testWidgets('mostra aguardando aprovação e depois a tela remota', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 800));
    final b = FakeViewerBackend();
    await tester.pumpWidget(app(b));
    await pumpN(tester);
    expect(find.textContaining('Conectando'), findsOneWidget);

    b.events$.add(viewerEvent(ViewerEventKind.waiting));
    await pumpN(tester);
    expect(find.text('Aguardando aprovação'), findsOneWidget);

    b.events$.add(viewerEvent(ViewerEventKind.connected));
    b.events$.add(viewerEvent(ViewerEventKind.monitors, monitors: monitors));
    b.events$.add(viewerEvent(ViewerEventKind.videoStarted,
        monitorId: 1, width: 1920, height: 1080, encoder: 'NVENC'));
    await pumpN(tester, 10);
    expect(find.byType(Texture), findsOneWidget);
    expect(b.calls, containsAll(['open:ID', 'connect', 'texture']));
    // Dois monitores: seletor visível.
    expect(find.text('Monitor 1'), findsOneWidget);
    expect(find.text('Monitor 2'), findsOneWidget);
    await tester.pump(const Duration(seconds: 1));
  });

  testWidgets('trocar monitor, atalho e tela cheia chamam o núcleo', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 800));
    final b = FakeViewerBackend();
    await connectWithVideo(tester, b);

    await tester.tap(find.text('Monitor 2'));
    await pumpN(tester);
    expect(b.calls, contains('monitor:2'));

    await tester.tap(find.byTooltip('Enviar atalho'));
    await pumpN(tester);
    await tester.tap(find.text('Alt + Tab'));
    await pumpN(tester);
    expect(b.vks, [(0x12, true), (0x09, true), (0x09, false), (0x12, false)]);

    await tester.tap(find.byTooltip('Tela cheia'));
    await pumpN(tester);
    expect(b.calls, contains('fullscreen:true'));
    await tester.pump(const Duration(seconds: 1));
  });

  testWidgets('teclado e mouse viram eventos remotos', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 800));
    final b = FakeViewerBackend();
    await connectWithVideo(tester, b);

    await tester.sendKeyDownEvent(LogicalKeyboardKey.keyA, physicalKey: PhysicalKeyboardKey.keyA);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.keyA, physicalKey: PhysicalKeyboardKey.keyA);
    expect(b.keys, [(0x00070004, true), (0x00070004, false)]);

    final center = tester.getCenter(find.byType(Texture));
    final gesture = await tester.createGesture(kind: PointerDeviceKind.mouse);
    await gesture.addPointer(location: center);
    await gesture.moveTo(center);
    await gesture.down(center);
    await gesture.up();
    await pumpN(tester);
    expect(b.moves, isNotEmpty);
    final (x, y) = b.moves.last;
    expect(x, closeTo(0.5, 0.02));
    expect(y, closeTo(0.5, 0.02));
    expect(b.buttons, [(0, true), (0, false)]);
    await tester.pump(const Duration(seconds: 1));
  });

  testWidgets('sessão somente de visualização não envia entrada', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 800));
    final b = FakeViewerBackend();
    await connectWithVideo(tester, b, canControl: false);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.keyA, physicalKey: PhysicalKeyboardKey.keyA);
    final center = tester.getCenter(find.byType(Texture));
    await tester.tapAt(center);
    await pumpN(tester);
    expect(b.keys, isEmpty);
    expect(b.buttons, isEmpty);
    expect(find.byTooltip('Enviar atalho'), findsNothing);
    await tester.pump(const Duration(seconds: 1));
  });

  testWidgets('falha e fim de sessão mostram mensagem e Voltar', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 800));
    final b = FakeViewerBackend()..connectThrows = true;
    await tester.pumpWidget(app(b));
    await pumpN(tester);
    expect(find.text('Não foi possível conectar'), findsOneWidget);
    expect(find.text('Voltar'), findsOneWidget);

    await tester.pumpWidget(const SizedBox());
    final b2 = FakeViewerBackend();
    await connectWithVideo(tester, b2);
    b2.events$.add(viewerEvent(ViewerEventKind.ended,
        message: 'O acesso deste dispositivo foi revogado.'));
    await pumpN(tester);
    expect(find.text('Sessão encerrada'), findsOneWidget);
    expect(find.textContaining('revogado'), findsOneWidget);
    await tester.pump(const Duration(seconds: 1));
  });

  testWidgets('sair da tela libera textura e desconecta', (tester) async {
    await tester.binding.setSurfaceSize(const Size(1280, 800));
    final b = FakeViewerBackend();
    await connectWithVideo(tester, b);
    await tester.pumpWidget(const SizedBox());
    await pumpN(tester);
    expect(b.calls, containsAll(['disposeTexture:7', 'disconnect']));
  });
}
