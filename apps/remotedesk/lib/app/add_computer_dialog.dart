import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'core_api.dart';
import 'theme.dart';

/// Cadastra um computador: endereço (digitado ou escolhido entre os
/// encontrados na rede) + código de pareamento exibido nele.
/// Retorna o computador cadastrado ou `null`.
class AddComputerDialog extends StatefulWidget {
  const AddComputerDialog({super.key, required this.api});

  final CoreApi api;

  @override
  State<AddComputerDialog> createState() => _AddComputerDialogState();
}

class _AddComputerDialogState extends State<AddComputerDialog> {
  final _address = TextEditingController();
  final _code = TextEditingController();
  List<DiscoveredHostView> _found = const [];
  Timer? _timer;
  bool _busy = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    _refresh();
    _timer = Timer.periodic(const Duration(seconds: 2), (_) => _refresh());
  }

  Future<void> _refresh() async {
    try {
      final list = await widget.api.discoveredHosts();
      if (mounted) {
        setState(() => _found = list.where((d) => !d.isSelf).toList());
      }
    } catch (_) {}
  }

  @override
  void dispose() {
    _timer?.cancel();
    _address.dispose();
    _code.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final address = _address.text.trim();
    final code = _code.text.trim();
    if (address.isEmpty || code.isEmpty) {
      setState(() => _error = 'Informe o endereço e o código.');
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final host = await widget.api.pairComputer(address, code);
      if (mounted) Navigator.of(context).pop(host);
    } catch (e) {
      if (mounted) {
        setState(() {
          _busy = false;
          _error = '$e';
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    return AlertDialog(
      title: const Text('Adicionar computador'),
      content: SizedBox(
        width: 460,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Text(
                'No outro computador, ative "Acesso remoto" e clique em '
                '"Adicionar dispositivo". Ele mostrará o endereço e o código.',
              ),
              const SizedBox(height: 16),
              Text('Encontrados na rede', style: t.bodySmall),
              const SizedBox(height: 4),
              if (_found.isEmpty)
                Text('Procurando… (computadores com o acesso remoto ativado)',
                    style: t.bodySmall)
              else
                for (final d in _found)
                  Card(
                    margin: const EdgeInsets.only(bottom: 6),
                    child: ListTile(
                      dense: true,
                      leading: const Icon(Icons.desktop_windows),
                      title: Text(d.name),
                      subtitle: Text(
                        d.compatible
                            ? '${d.address} · ID ${d.id}${d.known ? ' · já cadastrado' : ''}'
                            : '${d.address} · versão do RemoteDesk diferente',
                      ),
                      enabled: d.compatible,
                      onTap: () => setState(() => _address.text = d.address),
                    ),
                  ),
              const SizedBox(height: 12),
              TextField(
                controller: _address,
                enabled: !_busy,
                decoration: const InputDecoration(
                  labelText: 'Endereço',
                  hintText: '192.168.0.10 ou 192.168.0.10:47820',
                ),
              ),
              const SizedBox(height: 8),
              TextField(
                controller: _code,
                enabled: !_busy,
                decoration: const InputDecoration(
                  labelText: 'Código de pareamento',
                  hintText: '1234-5678',
                ),
                onSubmitted: (_) => _submit(),
              ),
              if (_error != null) ...[
                const SizedBox(height: 12),
                Text(_error!, style: const TextStyle(color: RdColors.danger)),
              ],
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: _busy ? null : () => Navigator.of(context).pop(),
          child: const Text('Cancelar'),
        ),
        FilledButton(
          onPressed: _busy ? null : _submit,
          child: _busy
              ? const SizedBox(
                  width: 18,
                  height: 18,
                  child: CircularProgressIndicator(strokeWidth: 2))
              : const Text('Cadastrar'),
        ),
      ],
    );
  }
}
