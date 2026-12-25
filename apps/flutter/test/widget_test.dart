import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:inkfinity_flutter/bridge/engine_api.dart';
import 'package:inkfinity_flutter/model/paper.dart';

void main() {
  group('InkFrame', () {
    test('empty frame has no vertices', () {
      expect(InkFrame.empty.isEmpty, isTrue);
      expect(InkFrame.empty.vertexCount, 0);
    });

    test('vertex count derives from the position buffer', () {
      final frame = InkFrame(
        Float32List.fromList(<double>[0, 0, 1, 1, 2, 2]),
        Int32List.fromList(<int>[0, 0, 0]),
      );
      expect(frame.vertexCount, 3);
      expect(frame.isEmpty, isFalse);
    });
  });

  group('paper presets', () {
    test('every ruling has geometry', () {
      for (final ruling in Ruling.values) {
        final geometry = rulingGeometry(ruling);
        switch (ruling) {
          case Ruling.blank:
            expect(geometry.linePitch, 0);
            expect(geometry.columnPitch, 0);
          case Ruling.ruled:
            expect(geometry.linePitch, 32);
            expect(geometry.columnPitch, 0);
          case Ruling.grid:
            expect(geometry.linePitch, 32);
            expect(geometry.columnPitch, 32);
          case Ruling.music:
            expect(geometry.staffLines, 5);
        }
      }
    });

    test('there are five sheet presets', () {
      expect(kSheets, hasLength(5));
    });
  });
}
