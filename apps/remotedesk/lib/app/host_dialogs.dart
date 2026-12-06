import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'core_api.dart';
import 'theme.dart';

String _mmss(int seconds) {
  final m = (seconds ~/ 60).toString().padLeft(2, '0');
  final s = (seconds % 60).toString().padLeft(2, '0');
  return '$m:$s';
}

/// Pedido de acesso remoto: "Permitir | Recusar", com expiração.
/// Retorna `true` (permitir), `false` (recusar) ou `null` (expirou).
class ApprovalDialog extends StatefulWidget {
  const ApprovalDialog({super.key, required this.event});

  final HostUiEvent event;

  @override
  State<ApprovalDialog> createState() => _ApprovalDialogState();
}

class _ApprovalDialogState extends State<ApprovalDialog> {
  late int _left = widget.event.timeoutSecs;
  Timer? _timer;

  @override
  void initState() {
    super.initState();
    _timer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (!mounted) return;
      setState(() => _left--);
      if (_left <= 0) {
        _timer?.cancel();
        Navigator.of(context).pop(null);
      }
    });
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final e = widget.event;
    final t = Theme.of(context).textTheme;
    return AlertDialog(
      icon: const Icon(Icons.screen_share_outlined,
          color: RdColors.warning, size: 36),
      title: const Text('Solicitação de acesso remoto'),
      content: SizedBox(
        width: 420,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('Dispositivo', style: t.bodySmall),
            Text(e.deviceName, style: t.titleMedium),
            Text('${e.platform} · ID ${e.deviceId} · ${e.remote}',
                style: t.bodySmall),
            const SizedBox(height: 16),
            Text('Permissões solicitadas', style: t.bodySmall),
            const SizedBox(height: 4),
            for (final p in e.permissions)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 2),
                child: Row(children: [
                  const Icon(Icons.check_circle_outline,
                      size: 16, color: RdColors.primary),
                  const SizedBox(width: 6),
                  Flexible(child: Text(p)),
                ]),
              ),
            const SizedBox(height: 16),
            Text('Só permita se você reconhece este dispositivo.',
                style: t.bodySmall),
            Text('Expira em ${_mmss(_left)}', style: t.bodySmall),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(false),
          child: const Text('Recusar'),
        ),
        FilledButton(
          onPressed: () => Navigator.of(context).pop(true),
          child: const Text('Permitir'),
        ),
      ],
    );
  }
}

/// Exibe o código de pareamento até o outro dispositivo concluir.
class PairingDialog extends StatefulWidget {
  const PairingDialog({
    super.key,
    required this.info,
    required this.events,
  });

  final PairingInfo info;
  final Stream<HostUiEvent> events;

  @override
  State<PairingDialog> createState() => _PairingDialogState();
}

class _PairingDialogState extends State<PairingDialog> {
  late int _left = widget.info.expiresInSecs;
  Timer? _timer;
  StreamSubscription<HostUiEvent>? _sub;
  String? _failure;

  @override
  void initState() {
    super.initState();
    _timer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (!mounted) return;
      setState(() => _left = (_left - 1).clamp(0, 1 << 30));
    });
    _sub = widget.events.listen((e) {
      if (!mounted) return;
      if (e.kind == HostUiEventKind.devicePaired) {
        Navigator.of(context).pop(e.deviceName);
      } else if (e.kind == HostUiEventKind.pairingFailed) {
        setState(() => _failure =
            'Tentativa com código incorreto de ${e.remote}. Confira o código.');
      }
    });
  }

  @override
  void dispose() {
    _timer?.cancel();
    _sub?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    final expired = _left <= 0;
    return AlertDialog(
      title: const Text('Adicionar dispositivo'),
      content: SizedBox(
        width: 440,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(
                'No outro dispositivo, informe o endereço e o código abaixo '
                'para cadastrar este computador.'),
            const SizedBox(height: 16),
            Text('Código de pareamento', style: t.bodySmall),
            SelectableText(
              widget.info.code,
              style: TextStyle(
                fontFamily: 'Consolas',
                fontSize: 36,
                fontWeight: FontWeight.w700,
                letterSpacing: 4,
                color: expired ? RdColors.textMuted : RdColors.primary,
              ),
            ),
            Text(
              expired
                  ? 'Código expirado. Feche e gere outro.'
                  : 'Válido por ${_mmss(_left)} · uso único',
              style: t.bodySmall,
            ),
            const SizedBox(height: 16),
            Text('Endereços deste computador', style: t.bodySmall),
            if (widget.info.addresses.isEmpty)
              const Text('Nenhuma rede encontrada.')
            else
              for (final a in widget.info.addresses)
                SelectableText(a,
                    style: const TextStyle(fontFamily: 'Consolas')),
            if (_failure != null) ...[
              const SizedBox(height: 12),
              Text(_failure!, style: const TextStyle(color: RdColors.danger)),
            ],
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(null),
          child: const Text('Fechar'),
        ),
      ],
    );
  }
}

/// Faixa visível enquanto houver sessão remota ativa neste computador.
class ActiveSessionsBanner extends StatelessWidget {
  const ActiveSessionsBanner({
    super.key,
    required this.sessions,
    required this.onDisconnect,
  });

  final List<SessionView> sessions;
  final void Function(SessionView) onDisconnect;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: RdColors.danger.withValues(alpha: 0.15),
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: RdColors.danger),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Row(children: [
            Icon(Icons.fiber_manual_record, color: RdColors.danger, size: 14),
            SizedBox(width: 8),
            Flexible(
              child: Text('Sessão remota ativa neste computador',
                  style: TextStyle(
                      fontWeight: FontWeight.w700, color: RdColors.text)),
            ),
          ]),
          const SizedBox(height: 8),
          for (final s in sessions)
            Padding(
              padding: const EdgeInsets.only(top: 4),
              child: Row(children: [
                Expanded(
                  child: Text(
                    '${s.deviceName} (${s.platform}) — '
                    '${s.canControl ? 'visualizando e controlando' : 'somente visualizando'}'
                    '${s.unattended ? ' · sem supervisão' : ''}',
                  ),
                ),
                TextButton.icon(
                  onPressed: () => onDisconnect(s),
                  style:
                      TextButton.styleFrom(foregroundColor: RdColors.danger),
                  icon: const Icon(Icons.close, size: 18),
                  label: const Text('Encerrar'),
                ),
              ]),
            ),
        ],
      ),
    );
  }
}
