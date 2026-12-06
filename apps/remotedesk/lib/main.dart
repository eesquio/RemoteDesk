import 'package:material_ui/material_ui.dart';

import 'app/core_api.dart';
import 'app/home_page.dart';
import 'app/theme.dart';
import 'app/viewer_backend.dart';
import 'src/rust/frb_generated.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  runApp(RemoteDeskApp(api: RustCoreApi()));
}

class RemoteDeskApp extends StatelessWidget {
  const RemoteDeskApp({super.key, required this.api});

  final CoreApi api;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'RemoteDesk',
      debugShowCheckedModeBanner: false,
      theme: buildTheme(),
      home: HomePage(api: api, viewer: RustViewerBackend()),
    );
  }
}
