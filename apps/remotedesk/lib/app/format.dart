/// Formata data/hora unix (segundos) como `dd/mm/aaaa hh:mm`, no horário local.
String formatUnix(int? seconds) {
  if (seconds == null) return 'Nunca';
  final d = DateTime.fromMillisecondsSinceEpoch(seconds * 1000);
  String two(int v) => v.toString().padLeft(2, '0');
  return '${two(d.day)}/${two(d.month)}/${d.year} ${two(d.hour)}:${two(d.minute)}';
}
