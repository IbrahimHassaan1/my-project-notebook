import 'package:flutter/painting.dart' show Color;

/// Notebook ruling drawn shell-side (the engine knows nothing about paper),
/// mirroring the web demo's `syncPaper` presets.
enum Ruling { blank, ruled, grid, music }

/// Sheet background presets, mirrored from the web `SHEETS` list.
class SheetPreset {
  const SheetPreset(this.name, this.color);
  final String name;
  final Color color;
}

const List<SheetPreset> kSheets = <SheetPreset>[
  SheetPreset('Cream', Color(0xFFFFF6E3)),
  SheetPreset('White', Color(0xFFFFFFFF)),
  SheetPreset('Yellow', Color(0xFFFFF7C9)),
  SheetPreset('Mint', Color(0xFFE1F7E8)),
  SheetPreset('Rose', Color(0xFFFDE4E6)),
];

/// World-space geometry of each ruling (the engine's paper pitch is 32 world
/// pixels; the music staff is five 1px lines 8 apart inside a 96 period).
class RulingGeometry {
  const RulingGeometry({
    required this.linePitch,
    required this.columnPitch,
    this.staffLines = 0,
    this.staffPitch = 0,
    this.staffPeriod = 0,
  });

  /// Horizontal line pitch in world units; `0` means none.
  final double linePitch;

  /// Vertical line pitch in world units; `0` means none.
  final double columnPitch;

  /// Music: lines per staff.
  final int staffLines;
  final double staffPitch;
  final double staffPeriod;
}

RulingGeometry rulingGeometry(Ruling ruling) => switch (ruling) {
      Ruling.blank => const RulingGeometry(linePitch: 0, columnPitch: 0),
      Ruling.ruled => const RulingGeometry(linePitch: 32, columnPitch: 0),
      Ruling.grid => const RulingGeometry(linePitch: 32, columnPitch: 32),
      Ruling.music => const RulingGeometry(
          linePitch: 0,
          columnPitch: 0,
          staffLines: 5,
          staffPitch: 8,
          staffPeriod: 96,
        ),
    };
