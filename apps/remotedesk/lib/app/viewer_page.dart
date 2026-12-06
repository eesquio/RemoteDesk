import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'core_api.dart';
import 'theme.dart';
import 'viewer_backend.dart';

/// Atalhos que o Windows local não deixa chegar ao app (são enviados pela
/// barra de ferramentas). Ctrl+Alt+Del não pode ser enviado: é protegido pelo
/// Windows.
class _Shortcut {
  const _Shortcut(this.label, this.vks);
  final String label;
  final List<int> vks;
}

const _shortcuts = [
  _Shortcut('Tecla Windows', [0x5B]),
  _Shortcut('Alt + Tab', [0x12, 0x09]),
  _Shortcut('Ctrl + Shift + Esc (Gerenciador de Tarefas)', [0x11, 0x10, 0x1B]),
  _Shortcut('Alt + F4', [0x12, 0x73]),
  _Shortcut('Win + D (área de trabalho)', [0x5B, 0x44]),
  _Shortcut('Win + L (bloquear)', [0x5B, 0x4C]),
];

enum _Phase { connecting, waiting, connected, failed, ended }

/// Tela de acesso remoto a um computador.
class ViewerPage extends StatefulWidget {
  const ViewerPage({
    super.key,
    required this.backend,
    required this.hostId,
    required this.hostName,
  });

  final ViewerBackend backend;
  final String hostId;
  final String hostName;

  @override
  State<ViewerPage> createState() => _ViewerPageState();
}

class _ViewerPageState extends State<ViewerPage> {
  ViewerBackend get _b => widget.backend;
  BigInt? _id;
  StreamSubscription<ViewerEvent>? _sub;
  _Phase _phase = _Phase.connecting;
  String _message = '';
  bool _canControl = false;
  bool _canView = false;
  List<MonitorView> _monitors = const [];
  int? _monitorId;
  int _videoW = 0;
  int _videoH = 0;
  String _encoder = '';
  int? _textureId;
  bool _fit = true;
  bool _fullscreen = false;
  bool _pointerInside = false;
  ViewerStats? _stats;
  Timer? _statsTimer;
  final _focus = FocusNode(debugLabel: 'visualizador');
  final _pressedKeys = <int>{};

  @override
  void initState() {
    super.initState();
    _start();
  }

  Future<void> _start() async {
    try {
      final id = await _b.open(widget.hostId);
      _id = id;
      _sub = _b.events(id).listen(_onEvent);
      await _b.connect(id);
    } catch (e) {
      if (!mounted || _phase == _Phase.failed) return;
      setState(() {
        _phase = _Phase.failed;
        _message = '$e';
      });
    }
  }

  Future<void> _onEvent(ViewerEvent e) async {
    if (!mounted) return;
    switch (e.kind) {
      case ViewerEventKind.waiting:
        setState(() => _phase = _Phase.waiting);
      case ViewerEventKind.connected:
        setState(() {
          _phase = _Phase.connected;
          _canView = e.canView;
          _canControl = e.canControl;
        });
        _statsTimer = Timer.periodic(const Duration(milliseconds: 500), (_) {
          final id = _id;
          if (id != null && mounted) setState(() => _stats = _b.stats(id));
        });
        _focus.requestFocus();
      case ViewerEventKind.failed:
        setState(() {
          _phase = _Phase.failed;
          _message = e.message;
        });
      case ViewerEventKind.monitors:
        setState(() {
          _monitors = e.monitors;
          _monitorId ??= e.monitors
              .firstWhere((m) => m.primary, orElse: () => e.monitors.first)
              .id;
        });
      case ViewerEventKind.videoStarted:
        setState(() {
          _monitorId = e.monitorId;
          _videoW = e.width;
          _videoH = e.height;
          _encoder = e.encoder;
        });
        if (_textureId == null && _id != null) {
          final t = await _b.createTexture(_id!);
          if (mounted) setState(() => _textureId = t);
        }
      case ViewerEventKind.videoStopped:
      case ViewerEventKind.notice:
        _snack(e.message);
      case ViewerEventKind.ended:
        setState(() {
          _phase = _Phase.ended;
          _message = e.message;
        });
        await _leaveFullscreen();
    }
  }

  void _snack(String text) {
    if (!mounted || text.isEmpty) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));
  }

  @override
  void dispose() {
    _statsTimer?.cancel();
    _sub?.cancel();
    final t = _textureId;
    if (t != null) _b.disposeTexture(t);
    final id = _id;
    if (id != null) _b.disconnect(id);
    if (_fullscreen) _b.setFullscreen(false);
    _focus.dispose();
    super.dispose();
  }

  Future<void> _leaveFullscreen() async {
    if (_fullscreen) {
      await _b.setFullscreen(false);
      if (mounted) setState(() => _fullscreen = false);
    }
  }

  Future<void> _toggleFullscreen() async {
    final v = !_fullscreen;
    await _b.setFullscreen(v);
    setState(() => _fullscreen = v);
    _focus.requestFocus();
  }

  Future<void> _selectMonitor(int id) async {
    if (_id == null || id == _monitorId) return;
    setState(() => _monitorId = id);
    try {
      await _b.selectMonitor(_id!, id);
    } catch (e) {
      _snack('$e');
    }
    _focus.requestFocus();
  }

  void _sendShortcut(_Shortcut s) {
    final id = _id;
    if (id == null) return;
    for (final k in s.vks) {
      _b.vk(id, k, true);
    }
    for (final k in s.vks.reversed) {
      _b.vk(id, k, false);
    }
    _focus.requestFocus();
  }

  // --- Entrada -------------------------------------------------------------

  void _move(Offset local) {
    final id = _id;
    if (id == null || !_canControl || _videoW == 0) return;
    _b.mouseMove(id, (local.dx / _videoW).clamp(0.0, 1.0),
        (local.dy / _videoH).clamp(0.0, 1.0));
  }

  static int? _button(int buttons) {
    if (buttons & kPrimaryMouseButton != 0) return 0;
    if (buttons & kSecondaryMouseButton != 0) return 1;
    if (buttons & kMiddleMouseButton != 0) return 2;
    if (buttons & kBackMouseButton != 0) return 3;
    if (buttons & kForwardMouseButton != 0) return 4;
    return null;
  }

  int _lastButtons = 0;

  void _buttons(int buttons) {
    final id = _id;
    if (id == null || !_canControl) return;
    final changed = buttons ^ _lastButtons;
    for (final bit in [
      kPrimaryMouseButton,
      kSecondaryMouseButton,
      kMiddleMouseButton,
      kBackMouseButton,
      kForwardMouseButton
    ]) {
      if (changed & bit != 0) {
        final b = _button(bit);
        if (b != null) _b.mouseButton(id, b, buttons & bit != 0);
      }
    }
    _lastButtons = buttons;
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent e) {
    final id = _id;
    if (id == null || !_canControl) return KeyEventResult.ignored;
    final usage = e.physicalKey.usbHidUsage;
    if (e is KeyDownEvent || e is KeyRepeatEvent) {
      _pressedKeys.add(usage);
      _b.key(id, usage, true);
    } else if (e is KeyUpEvent) {
      _pressedKeys.remove(usage);
      _b.key(id, usage, false);
    }
    return KeyEventResult.handled;
  }

  void _onFocusChange(bool focused) {
    // Evita teclas "presas" no computador remoto ao trocar de janela.
    final id = _id;
    if (!focused && id != null && _pressedKeys.isNotEmpty) {
      _pressedKeys.clear();
      _b.releaseAll(id);
    }
  }

  // --- Interface -----------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: Colors.black,
      body: SafeArea(
        child: Column(
          children: [
            if (!_fullscreen || _phase != _Phase.connected) _toolbar(),
            Expanded(child: _body()),
          ],
        ),
      ),
    );
  }

  Widget _toolbar() {
    final t = Theme.of(context).textTheme;
    final s = _stats;
    return Container(
      color: RdColors.surface,
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
      child: Row(
        children: [
          IconButton(
            tooltip: 'Desconectar',
            icon: const Icon(Icons.close, color: RdColors.danger),
            onPressed: () => Navigator.of(context).maybePop(),
          ),
          const SizedBox(width: 4),
          Flexible(
            child: Text(widget.hostName,
                overflow: TextOverflow.ellipsis, style: t.titleMedium),
          ),
          if (_phase == _Phase.connected && s != null && _videoW > 0) ...[
            const SizedBox(width: 12),
            Flexible(
              child: Text(
                '${s.fps.toStringAsFixed(0)} FPS · '
                '${(s.kbps / 1000).toStringAsFixed(1)} Mbit/s'
                '${_encoder.isNotEmpty ? ' · $_encoder' : ''}',
                overflow: TextOverflow.ellipsis,
                style: t.bodySmall,
              ),
            ),
          ],
          const Spacer(),
          if (_phase == _Phase.connected) ...[
            if (_monitors.length > 1)
              _MonitorSelector(
                monitors: _monitors,
                selected: _monitorId,
                onSelect: _selectMonitor,
              ),
            IconButton(
              tooltip: _fit ? 'Tamanho real' : 'Ajustar à janela',
              icon: Icon(_fit ? Icons.fit_screen : Icons.aspect_ratio),
              onPressed: () {
                setState(() => _fit = !_fit);
                _focus.requestFocus();
              },
            ),
            if (_canControl)
              PopupMenuButton<_Shortcut>(
                tooltip: 'Enviar atalho',
                icon: const Icon(Icons.keyboard_command_key),
                onSelected: _sendShortcut,
                itemBuilder: (_) => [
                  for (final sc in _shortcuts)
                    PopupMenuItem(value: sc, child: Text(sc.label)),
                ],
              ),
            IconButton(
              tooltip: _fullscreen ? 'Sair da tela cheia' : 'Tela cheia',
              icon: Icon(_fullscreen ? Icons.fullscreen_exit : Icons.fullscreen),
              onPressed: _toggleFullscreen,
            ),
          ],
        ],
      ),
    );
  }

  Widget _status(IconData icon, String title, String text,
      {bool busy = false, bool back = false}) {
    final t = Theme.of(context).textTheme;
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (busy)
              const CircularProgressIndicator()
            else
              Icon(icon, size: 48, color: RdColors.textMuted),
            const SizedBox(height: 16),
            Text(title, style: t.titleMedium, textAlign: TextAlign.center),
            const SizedBox(height: 8),
            Text(text, style: t.bodySmall, textAlign: TextAlign.center),
            if (back) ...[
              const SizedBox(height: 16),
              FilledButton(
                onPressed: () => Navigator.of(context).maybePop(),
                child: const Text('Voltar'),
              ),
            ],
          ],
        ),
      ),
    );
  }

  Widget _body() {
    switch (_phase) {
      case _Phase.connecting:
        return _status(Icons.link, 'Conectando a ${widget.hostName}…',
            'Estabelecendo conexão segura.',
            busy: true);
      case _Phase.waiting:
        return _status(Icons.hourglass_top, 'Aguardando aprovação',
            'Peça para alguém clicar em "Permitir" em ${widget.hostName}.',
            busy: true);
      case _Phase.failed:
        return _status(Icons.error_outline, 'Não foi possível conectar',
            _message,
            back: true);
      case _Phase.ended:
        return _status(Icons.link_off, 'Sessão encerrada', _message, back: true);
      case _Phase.connected:
        if (!_canView) {
          return _status(Icons.visibility_off, 'Sem permissão de visualização',
              'O computador remoto não permite ver a tela desta sessão.');
        }
        if (_textureId == null || _videoW == 0) {
          return _status(Icons.desktop_windows, 'Recebendo a tela…',
              'Aguardando a primeira imagem.',
              busy: true);
        }
        return _video();
    }
  }

  Widget _video() {
    final screen = SizedBox(
      width: _videoW.toDouble(),
      height: _videoH.toDouble(),
      child: MouseRegion(
        cursor: _canControl ? SystemMouseCursors.basic : MouseCursor.defer,
        onEnter: (_) => setState(() => _pointerInside = true),
        onExit: (_) => setState(() => _pointerInside = false),
        child: Listener(
          onPointerHover: (e) => _move(e.localPosition),
          onPointerMove: (e) {
            _move(e.localPosition);
          },
          onPointerDown: (e) {
            _focus.requestFocus();
            _move(e.localPosition);
            _buttons(e.buttons);
          },
          onPointerUp: (e) => _buttons(e.buttons),
          onPointerSignal: (e) {
            final id = _id;
            if (e is PointerScrollEvent && id != null && _canControl) {
              _b.mouseWheel(id, (-e.scrollDelta.dx * 1.2).round(),
                  (-e.scrollDelta.dy * 1.2).round());
            }
          },
          child: Stack(
            children: [
              Positioned.fill(child: Texture(textureId: _textureId!)),
              if (!_pointerInside && (_stats?.cursorVisible ?? false))
                Positioned(
                  left: _stats!.cursorX.toDouble(),
                  top: _stats!.cursorY.toDouble(),
                  child: const IgnorePointer(
                    child: Icon(Icons.near_me,
                        size: 22, color: Colors.white, textDirection: TextDirection.rtl),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
    final content = _fit
        ? Center(child: FittedBox(fit: BoxFit.contain, child: screen))
        : SingleChildScrollView(
            scrollDirection: Axis.vertical,
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: screen,
            ),
          );
    return Focus(
      focusNode: _focus,
      autofocus: true,
      onKeyEvent: _onKey,
      onFocusChange: _onFocusChange,
      child: Stack(
        children: [
          Positioned.fill(child: content),
          if (_fullscreen)
            Positioned(
              top: 8,
              right: 8,
              child: Material(
                color: RdColors.surface.withValues(alpha: 0.8),
                borderRadius: BorderRadius.circular(8),
                child: IconButton(
                  tooltip: 'Sair da tela cheia',
                  icon: const Icon(Icons.fullscreen_exit),
                  onPressed: _toggleFullscreen,
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _MonitorSelector extends StatelessWidget {
  const _MonitorSelector({
    required this.monitors,
    required this.selected,
    required this.onSelect,
  });

  final List<MonitorView> monitors;
  final int? selected;
  final ValueChanged<int> onSelect;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 4),
      child: SegmentedButton<int>(
        showSelectedIcon: false,
        segments: [
          for (var i = 0; i < monitors.length; i++)
            ButtonSegment(
              value: monitors[i].id,
              tooltip: '${monitors[i].name} — ${monitors[i].width}×${monitors[i].height}',
              label: Text('Monitor ${i + 1}'),
            ),
        ],
        selected: {?selected},
        onSelectionChanged: (s) => onSelect(s.first),
      ),
    );
  }
}
