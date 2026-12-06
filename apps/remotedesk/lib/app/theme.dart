import 'package:material_ui/material_ui.dart';

/// Paleta do RemoteDesk: tema escuro com azul predominante.
class RdColors {
  static const background = Color(0xFF0B1220);
  static const surface = Color(0xFF111A2E);
  static const surfaceHigh = Color(0xFF17233D);
  static const border = Color(0xFF22324F);
  static const primary = Color(0xFF3B82F6);
  static const primarySoft = Color(0xFF1E3A6B);
  static const text = Color(0xFFE6EDF7);
  static const textMuted = Color(0xFF93A4C3);
  static const success = Color(0xFF22C55E);
  static const warning = Color(0xFFF59E0B);
  static const danger = Color(0xFFEF4444);
}

ThemeData buildTheme() {
  final scheme = ColorScheme.fromSeed(
    seedColor: RdColors.primary,
    brightness: Brightness.dark,
  ).copyWith(
    primary: RdColors.primary,
    surface: RdColors.surface,
    error: RdColors.danger,
  );
  return ThemeData(
    colorScheme: scheme,
    scaffoldBackgroundColor: RdColors.background,
    cardTheme: CardThemeData(
      color: RdColors.surface,
      elevation: 0,
      margin: EdgeInsets.zero,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(16),
        side: const BorderSide(color: RdColors.border),
      ),
    ),
    textTheme: const TextTheme(
      headlineSmall: TextStyle(fontWeight: FontWeight.w700, color: RdColors.text),
      titleMedium: TextStyle(fontWeight: FontWeight.w600, color: RdColors.text),
      bodyMedium: TextStyle(color: RdColors.text),
      bodySmall: TextStyle(color: RdColors.textMuted),
    ),
    dividerColor: RdColors.border,
  );
}
