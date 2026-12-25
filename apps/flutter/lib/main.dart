import 'package:flutter/material.dart';

import 'ui/home_screen.dart';

void main() {
  runApp(const InkfinityApp());
}

/// Root of the Inkfinity Flutter shell. The engine is loaded lazily per opened
/// notebook (in [NotebookScreen]), so the library home needs no native library.
class InkfinityApp extends StatelessWidget {
  const InkfinityApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Inkfinity',
      theme: ThemeData(colorSchemeSeed: Colors.indigo, useMaterial3: true),
      home: const HomeScreen(),
    );
  }
}
