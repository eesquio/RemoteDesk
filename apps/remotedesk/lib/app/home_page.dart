import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'add_computer_dialog.dart';
import 'core_api.dart';
import 'format.dart';
import 'host_dialogs.dart';
import 'theme.dart';
import 'viewer_backend.dart';
import 'viewer_page.dart';

class HomePage extends StatefulWidget {
  const HomePage({super.key, required this.api, required this.viewer});

  final CoreApi api;
  final ViewerBackend viewer;

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  DeviceInfo? _device;
  HostStatus? _host;
  List<KnownHostView> _hosts = const [];
  List<AuthorizedDeviceView> _devices = const [];
  String? _error;
  bool _loading = true;
  bool _hostBusy = false;
  bool _autoStartTried = false;

  /// Eventos do Host retransmitidos para vários ouvintes (página e diálogos).
  final _events = StreamController<HostUiEvent>.broadcast();
  StreamSubscription<HostUiEvent>? _eventSub;

  @override
  void initState() {
    super.initState();
    _load();
    // Atualiza o estado "disponível na rede local" dos computadores.
    _onlineTimer = Timer.periodic(const Duration(seconds: 5), (_) async {
      if (!mounted || _device == null) return;
      try {
        final hosts = await widget.api.knownHosts();
        if (mounted) setState(() => _hosts = hosts);
      } catch (_) {}
    });
  }

  Timer? _onlineTimer;

  @override
  void dispose() {
    _eventSub?.cancel();
    _onlineTimer?.cancel();
    _events.close();
    super.dispose();
  }

  Future<void> _load() async {
    setState(() => _loading = true);
    try {
      final device = await widget.api.init();
      widget.api.startDiscovery().ignore();
      _eventSub ??= widget.api.hostEvents().listen(_onHostEvent);
      var host = await widget.api.hostStatus();
      // Reativa o acesso remoto se o usuário o deixou ativado.
      if (!_autoStartTried && host.enabledSetting && !host.running) {
        _autoStartTried = true;
        try {
          host = await widget.api.hostStart();
        } catch (e) {
          _snack('Não foi possível reativar o acesso remoto: $e');
        }
      }
      _autoStartTried = true;
      final hosts = await widget.api.knownHosts();
      final devices = await widget.api.authorizedDevices();
      if (!mounted) return;
      setState(() {
        _device = device;
        _host = host;
        _hosts = hosts;
        _devices = devices;
        _error = null;
        _loading = false;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _error = e.toString();
        _loading = false;
      });
    }
  }

  Future<void> _refreshHost() async {
    try {
      final host = await widget.api.hostStatus();
      final devices = await widget.api.authorizedDevices();
      if (!mounted) return;
      setState(() {
        _host = host;
        _devices = devices;
      });
    } catch (_) {}
  }

  void _snack(String text) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
        .showSnackBar(SnackBar(content: Text(text)));
  }

  Future<void> _onHostEvent(HostUiEvent e) async {
    _events.add(e);
    switch (e.kind) {
      case HostUiEventKind.approvalRequested:
        if (!mounted) return;
        final answer = await showDialog<bool>(
          context: context,
          barrierDismissible: false,
          builder: (_) => ApprovalDialog(event: e),
        );
        await widget.api.respondApproval(e.requestId, answer == true);
        if (answer == null) _snack('A solicitação de ${e.deviceName} expirou.');
      case HostUiEventKind.sessionStarted:
        _snack('Sessão remota iniciada por ${e.deviceName}.');
        await _refreshHost();
      case HostUiEventKind.sessionEnded:
        _snack('Sessão de ${e.deviceName} encerrada: ${e.reason}');
        await _refreshHost();
      case HostUiEventKind.devicePaired:
        await _refreshHost();
      case HostUiEventKind.connectionRejected:
        _snack('Conexão recusada (${e.deviceName}, ${e.remote}): ${e.reason}');
      case HostUiEventKind.pairingFailed:
        break;
    }
  }

  Future<void> _toggleHost(bool enable) async {
    setState(() => _hostBusy = true);
    try {
      final status =
          enable ? await widget.api.hostStart() : await widget.api.hostStop();
      if (!mounted) return;
      setState(() => _host = status);
      if (enable) {
        _snack('Acesso remoto ativado. Se o Windows perguntar, permita o '
            'RemoteDesk somente em redes privadas.');
      }
    } catch (e) {
      _snack('$e');
    } finally {
      if (mounted) setState(() => _hostBusy = false);
    }
  }

  Future<void> _addDevice() async {
    try {
      final info = await widget.api.startPairing();
      if (!mounted) return;
      final paired = await showDialog<String>(
        context: context,
        builder: (_) => PairingDialog(info: info, events: _events.stream),
      );
      if (paired == null) {
        await widget.api.cancelPairing();
      } else {
        _snack('"$paired" foi pareado e pode solicitar acesso.');
      }
      await _refreshHost();
    } catch (e) {
      _snack('$e');
    }
  }

  Future<void> _addComputer() async {
    final host = await showDialog<KnownHostView>(
      context: context,
      builder: (_) => AddComputerDialog(api: widget.api),
    );
    if (host != null) {
      _snack('"${host.name}" foi cadastrado. Clique em Conectar para acessar.');
      await _load();
    }
  }

  Future<void> _connect(KnownHostView h) async {
    await Navigator.of(context).push(MaterialPageRoute<void>(
      builder: (_) => ViewerPage(
        backend: widget.viewer,
        hostId: h.id,
        hostName: h.name,
      ),
    ));
    await _load();
  }

  Future<void> _removeHost(KnownHostView h) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Remover computador?'),
        content: Text('"${h.name}" sairá da sua lista. Para acessá-lo de novo '
            'será preciso cadastrá-lo com um novo código.'),
        actions: [
          TextButton(
              onPressed: () => Navigator.pop(ctx, false),
              child: const Text('Cancelar')),
          FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: const Text('Remover')),
        ],
      ),
    );
    if (ok != true) return;
    await widget.api.removeKnownHost(h.id);
    await _load();
  }

  Future<void> _disconnect(SessionView s) async {
    await widget.api.disconnectSession(s.sessionId);
    await _refreshHost();
  }

  Future<void> _revoke(AuthorizedDeviceView d) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Revogar acesso?'),
        content: Text(
          '"${d.name}" não poderá mais acessar este computador. '
          'Sessões ativas desse dispositivo serão encerradas. '
          'Para voltar a acessar, será necessário um novo pareamento.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: const Text('Cancelar'),
          ),
          FilledButton(
            style: FilledButton.styleFrom(backgroundColor: RdColors.danger),
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('Revogar'),
          ),
        ],
      ),
    );
    if (confirmed != true) return;
    try {
      await widget.api.revokeDevice(d.id);
      _snack('Acesso de "${d.name}" revogado.');
    } catch (e) {
      _snack('Não foi possível revogar: $e');
    }
    await _load();
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      body: SafeArea(
        child: _loading && _device == null && _error == null
            ? const Center(child: CircularProgressIndicator())
            : RefreshIndicator(
                onRefresh: _load,
                child: LayoutBuilder(
                  builder: (context, c) => _content(c.maxWidth),
                ),
              ),
      ),
    );
  }

  Widget _content(double width) {
    final wide = width >= 900;
    final pad = width < 600 ? 16.0 : 24.0;
    final header = _Header(version: _device?.version, onRefresh: _load);

    if (_error != null) {
      return ListView(
        padding: EdgeInsets.all(pad),
        children: [
          header,
          const SizedBox(height: 16),
          _ErrorCard(message: _error!, onRetry: _load),
        ],
      );
    }

    final sessions = _host?.sessions ?? const <SessionView>[];
    final banner = sessions.isEmpty
        ? null
        : ActiveSessionsBanner(sessions: sessions, onDisconnect: _disconnect);
    final myComputer = _MyComputerCard(
      device: _device!,
      host: _host,
      busy: _hostBusy,
      onToggle: _toggleHost,
      onAddDevice: _addDevice,
    );
    final hosts = _SectionCard(
      icon: Icons.computer,
      title: 'Meus Computadores',
      emptyText: 'Nenhum computador cadastrado ainda. Use "Adicionar" para '
          'cadastrar um computador com o código exibido nele.',
      action: TextButton.icon(
        onPressed: _addComputer,
        icon: const Icon(Icons.add, size: 18),
        label: const Text('Adicionar'),
      ),
      children: [
        for (final h in _hosts)
          _HostTile(
            host: h,
            onConnect: () => _connect(h),
            onRemove: () => _removeHost(h),
          ),
      ],
    );
    final authorized = _SectionCard(
      icon: Icons.verified_user_outlined,
      title: 'Dispositivos Autorizados',
      emptyText: 'Nenhum dispositivo pode acessar este computador.',
      children: [
        for (final d in _devices)
          _AuthorizedTile(device: d, onRevoke: () => _revoke(d)),
      ],
    );
    const notice = _InfoBanner(
      text: 'Para acessar outro computador: ative o acesso remoto nele, '
          'clique em "Adicionar dispositivo" e use "Adicionar" em Meus '
          'Computadores com o código exibido. A descoberta na rede não dá '
          'acesso: cada conexão precisa de aprovação ou autorização prévia.',
    );

    if (wide) {
      return ListView(
        padding: EdgeInsets.all(pad),
        children: [
          header,
          const SizedBox(height: 20),
          if (banner != null) ...[banner, const SizedBox(height: 16)],
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Expanded(
                flex: 2,
                child: Column(
                  children: [myComputer, const SizedBox(height: 16), notice],
                ),
              ),
              const SizedBox(width: 16),
              Expanded(
                flex: 3,
                child: Column(
                  children: [hosts, const SizedBox(height: 16), authorized],
                ),
              ),
            ],
          ),
        ],
      );
    }
    return ListView(
      padding: EdgeInsets.all(pad),
      children: [
        header,
        const SizedBox(height: 16),
        if (banner != null) ...[banner, const SizedBox(height: 16)],
        myComputer,
        const SizedBox(height: 16),
        hosts,
        const SizedBox(height: 16),
        authorized,
        const SizedBox(height: 16),
        notice,
      ],
    );
  }
}


class _Header extends StatelessWidget {
  const _Header({required this.version, required this.onRefresh});
  final String? version;
  final VoidCallback onRefresh;

  @override
  Widget build(BuildContext context) {
    return Row(
      children: [
        Container(
          padding: const EdgeInsets.all(10),
          decoration: BoxDecoration(
            color: RdColors.primarySoft,
            borderRadius: BorderRadius.circular(12),
          ),
          child: const Icon(Icons.desktop_windows_outlined,
              color: RdColors.primary),
        ),
        const SizedBox(width: 12),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('RemoteDesk',
                  style: Theme.of(context).textTheme.headlineSmall),
              if (version != null)
                Text('Versão $version',
                    style: Theme.of(context).textTheme.bodySmall),
            ],
          ),
        ),
        IconButton(
          tooltip: 'Atualizar',
          onPressed: onRefresh,
          icon: const Icon(Icons.refresh),
        ),
      ],
    );
  }
}

class _MyComputerCard extends StatelessWidget {
  const _MyComputerCard({
    required this.device,
    required this.host,
    required this.busy,
    required this.onToggle,
    required this.onAddDevice,
  });
  final DeviceInfo device;
  final HostStatus? host;
  final bool busy;
  final ValueChanged<bool> onToggle;
  final VoidCallback onAddDevice;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(20),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(children: [
              const Icon(Icons.laptop_windows, color: RdColors.primary),
              const SizedBox(width: 8),
              Flexible(child: Text('Meu Computador', style: t.titleMedium)),
            ]),
            const SizedBox(height: 16),
            Text(device.name,
                style: t.headlineSmall?.copyWith(fontSize: 22)),
            const SizedBox(height: 4),
            Text(device.platform, style: t.bodySmall),
            const SizedBox(height: 16),
            Text('ID do dispositivo', style: t.bodySmall),
            const SizedBox(height: 4),
            Row(children: [
              Expanded(
                child: SelectableText(
                  device.deviceId,
                  style: const TextStyle(
                    fontFamily: 'Consolas',
                    fontSize: 18,
                    letterSpacing: 1.2,
                    color: RdColors.text,
                  ),
                ),
              ),
              IconButton(
                tooltip: 'Copiar ID',
                icon: const Icon(Icons.copy, size: 18),
                onPressed: () {
                  Clipboard.setData(ClipboardData(text: device.deviceId));
                  ScaffoldMessenger.of(context).showSnackBar(
                    const SnackBar(content: Text('ID copiado.')),
                  );
                },
              ),
            ]),
            const SizedBox(height: 8),
            Text(
              'Este ID identifica o computador de forma única e segura. '
              'Ele não muda com o endereço de rede.',
              style: t.bodySmall,
            ),
            if (host != null && host!.screenSharing) ...[
              const Divider(height: 32),
              _HostSection(
                host: host!,
                busy: busy,
                onToggle: onToggle,
                onAddDevice: onAddDevice,
              ),
            ],
          ],
        ),
      ),
    );
  }
}

class _HostSection extends StatelessWidget {
  const _HostSection({
    required this.host,
    required this.busy,
    required this.onToggle,
    required this.onAddDevice,
  });
  final HostStatus host;
  final bool busy;
  final ValueChanged<bool> onToggle;
  final VoidCallback onAddDevice;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    final running = host.running;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(children: [
          Icon(running ? Icons.wifi_tethering : Icons.wifi_tethering_off,
              color: running ? RdColors.success : RdColors.textMuted),
          const SizedBox(width: 8),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text('Acesso remoto', style: t.titleMedium),
                Text(
                  running
                      ? 'Ativado · aguardando conexões autorizadas'
                      : 'Desativado · ninguém pode acessar este computador',
                  style: t.bodySmall,
                ),
              ],
            ),
          ),
          busy
              ? const SizedBox(
                  width: 24,
                  height: 24,
                  child: CircularProgressIndicator(strokeWidth: 2))
              : Switch(value: running, onChanged: onToggle),
        ]),
        if (running) ...[
          const SizedBox(height: 12),
          Text('Endereços deste computador', style: t.bodySmall),
          if (host.addresses.isEmpty)
            Text('Nenhuma rede encontrada.', style: t.bodySmall)
          else
            for (final a in host.addresses)
              SelectableText(a,
                  style: const TextStyle(
                      fontFamily: 'Consolas', color: RdColors.text)),
          const SizedBox(height: 12),
          OutlinedButton.icon(
            onPressed: onAddDevice,
            icon: const Icon(Icons.add_link),
            label: const Text('Adicionar dispositivo'),
          ),
        ],
      ],
    );
  }
}

class _SectionCard extends StatelessWidget {
  const _SectionCard({
    required this.icon,
    required this.title,
    required this.emptyText,
    required this.children,
    this.action,
  });

  final IconData icon;
  final String title;
  final String emptyText;
  final List<Widget> children;
  final Widget? action;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(20),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(children: [
              Icon(icon, color: RdColors.primary),
              const SizedBox(width: 8),
              Expanded(child: Text(title, style: t.titleMedium)),
              ?action,
            ]),
            const SizedBox(height: 12),
            if (children.isEmpty)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 12),
                child: Text(emptyText, style: t.bodySmall),
              )
            else
              ...children,
          ],
        ),
      ),
    );
  }
}

class _HostTile extends StatelessWidget {
  const _HostTile({
    required this.host,
    required this.onConnect,
    required this.onRemove,
  });
  final KnownHostView host;
  final VoidCallback onConnect;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    return Container(
      margin: const EdgeInsets.only(top: 8),
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: RdColors.surfaceHigh,
        borderRadius: BorderRadius.circular(12),
      ),
      child: Row(children: [
        const Icon(Icons.desktop_windows, color: RdColors.textMuted),
        const SizedBox(width: 12),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(host.name, style: t.titleMedium),
              Row(children: [
                Icon(Icons.circle,
                    size: 10,
                    color: host.online ? RdColors.success : RdColors.textMuted),
                const SizedBox(width: 6),
                Flexible(
                  child: Text(
                    host.online
                        ? 'Disponível na rede local'
                        : 'Não encontrado na rede local agora',
                    style: t.bodySmall,
                  ),
                ),
              ]),
              Text('ID ${host.id}', style: t.bodySmall),
              Text('Última conexão: ${formatUnix(host.lastConnectedAt)}',
                  style: t.bodySmall),
            ],
          ),
        ),
        FilledButton.icon(
          onPressed: onConnect,
          icon: const Icon(Icons.play_arrow, size: 18),
          label: const Text('Conectar'),
        ),
        PopupMenuButton<String>(
          tooltip: 'Opções',
          onSelected: (v) {
            if (v == 'remove') onRemove();
          },
          itemBuilder: (_) => const [
            PopupMenuItem(value: 'remove', child: Text('Remover da lista')),
          ],
        ),
      ]),
    );
  }
}

class _AuthorizedTile extends StatelessWidget {
  const _AuthorizedTile({required this.device, required this.onRevoke});
  final AuthorizedDeviceView device;
  final VoidCallback onRevoke;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    final perms = <String>[
      if (device.viewScreen) 'Visualizar tela',
      if (device.controlInput) 'Controlar',
      if (device.sendFiles) 'Enviar arquivos',
      if (device.receiveFiles) 'Receber arquivos',
    ];
    return Container(
      margin: const EdgeInsets.only(top: 8),
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: RdColors.surfaceHigh,
        borderRadius: BorderRadius.circular(12),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(children: [
            Icon(
              device.platform == 'Android'
                  ? Icons.tablet_android
                  : Icons.desktop_windows,
              color: RdColors.textMuted,
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(device.name, style: t.titleMedium),
                  Text('${device.platform} · ID ${device.id}',
                      style: t.bodySmall),
                ],
              ),
            ),
            TextButton.icon(
              onPressed: onRevoke,
              style: TextButton.styleFrom(foregroundColor: RdColors.danger),
              icon: const Icon(Icons.block, size: 18),
              label: const Text('Revogar'),
            ),
          ]),
          const SizedBox(height: 10),
          Wrap(spacing: 6, runSpacing: 6, children: [
            for (final p in perms) _Chip(text: p, color: RdColors.primary),
            _Chip(
              text: device.unattended
                  ? 'Acesso não supervisionado: ativado'
                  : 'Requer aprovação',
              color: device.unattended ? RdColors.warning : RdColors.success,
            ),
          ]),
          const SizedBox(height: 6),
          Text('Última conexão: ${formatUnix(device.lastConnectedAt)}',
              style: t.bodySmall),
        ],
      ),
    );
  }
}

class _Chip extends StatelessWidget {
  const _Chip({required this.text, required this.color});
  final String text;
  final Color color;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
      decoration: BoxDecoration(
        color: color.withValues(alpha: 0.15),
        borderRadius: BorderRadius.circular(20),
        border: Border.all(color: color.withValues(alpha: 0.4)),
      ),
      child: Text(text, style: TextStyle(color: color, fontSize: 12)),
    );
  }
}

class _InfoBanner extends StatelessWidget {
  const _InfoBanner({required this.text});
  final String text;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: RdColors.primarySoft.withValues(alpha: 0.5),
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: RdColors.primarySoft),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Icon(Icons.info_outline, color: RdColors.primary, size: 20),
          const SizedBox(width: 10),
          Expanded(
            child: Text(text, style: Theme.of(context).textTheme.bodySmall),
          ),
        ],
      ),
    );
  }
}

class _ErrorCard extends StatelessWidget {
  const _ErrorCard({required this.message, required this.onRetry});
  final String message;
  final VoidCallback onRetry;

  @override
  Widget build(BuildContext context) {
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(20),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Row(children: [
              Icon(Icons.error_outline, color: RdColors.danger),
              SizedBox(width: 8),
              Flexible(child: Text('Não foi possível iniciar o RemoteDesk')),
            ]),
            const SizedBox(height: 12),
            SelectableText(message,
                style: Theme.of(context).textTheme.bodySmall),
            const SizedBox(height: 12),
            OutlinedButton(
              onPressed: onRetry,
              child: const Text('Tentar novamente'),
            ),
          ],
        ),
      ),
    );
  }
}
