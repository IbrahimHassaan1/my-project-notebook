import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:inkfinity_flutter/state/notebook_controller.dart';

import 'fake_engine.dart';

NotebookController buildController() => NotebookController(
      engine: FakeEngineApi(),
      surfaceWidth: 800,
      surfaceHeight: 600,
    );

void main() {
  group('NotebookController', () {
    test('constructor starts a blank session and reads the first frame', () {
      final fake = FakeEngineApi();
      NotebookController(engine: fake, surfaceWidth: 800, surfaceHeight: 600);
      expect(fake.log, containsAllInOrder(<String>['initBlank', 'setPen', 'readFrame']));
    });

    test('switching tools discards the in-progress stroke', () {
      final c = buildController();
      c.onPointerDown(1, const Offset(10, 10), 1);
      c.onPointerMove(1, const Offset(20, 20), 1);
      expect(c.livePoints.length, 2);
      c.setTool(InkTool.eraser);
      expect(c.tool, InkTool.eraser);
      expect(c.livePoints, isEmpty);
    });

    test('a pen stroke accumulates samples and submits on pointer up', () {
      final fake = FakeEngineApi();
      final c = NotebookController(engine: fake, surfaceWidth: 800, surfaceHeight: 600);
      c.onPointerDown(1, const Offset(0, 0), 1);
      c.onPointerMove(1, const Offset(5, 5), 0.5);
      c.onPointerMove(1, const Offset(10, 10), 0.8);
      expect(c.livePoints.length, 3);
      c.onPointerUp(1);
      expect(fake.strokesSubmitted, 1);
      expect(fake.lastStrokeCount, 3);
      expect(fake.lastStagingLength, 3 * 3); // x, y, pressure triplets
    });

    test('eraser submits an erase, not a stroke', () {
      final fake = FakeEngineApi();
      final c = NotebookController(engine: fake, surfaceWidth: 800, surfaceHeight: 600);
      c.setTool(InkTool.eraser);
      c.onPointerDown(1, const Offset(0, 0), 1);
      c.onPointerMove(1, const Offset(4, 4), 1);
      c.onPointerUp(1);
      expect(fake.erasesSubmitted, 1);
      expect(fake.strokesSubmitted, 0);
    });

    test('hand tool pans and seals the gesture on pointer up', () {
      final fake = FakeEngineApi();
      final c = NotebookController(engine: fake, surfaceWidth: 800, surfaceHeight: 600);
      c.setTool(InkTool.hand);
      c.onPointerDown(1, const Offset(0, 0), 1);
      c.onPointerMove(1, const Offset(30, 10), 1);
      expect(fake.log, contains('pan'));
      c.onPointerUp(1);
      expect(fake.gestureEnds, 1);
    });

    test('open flow seeds, loads every page, then drops the seed', () {
      final fake = FakeEngineApi();
      final c = NotebookController(engine: fake, surfaceWidth: 800, surfaceHeight: 600);
      c.openPages(<Uint8List>[
        Uint8List.fromList(<int>[1, 2, 3]),
        Uint8List.fromList(<int>[4, 5, 6]),
      ]);
      expect(
        fake.log,
        containsAllInOrder(<String>['initBlank', 'loadPage', 'loadPage', 'removePage(0)']),
      );
      expect(c.pageCount, 2);
    });

    test('exportAllPages visits every page and restores the active one', () {
      final fake = FakeEngineApi();
      final c = NotebookController(engine: fake, surfaceWidth: 800, surfaceHeight: 600);
      c.openPages(<Uint8List>[
        Uint8List.fromList(<int>[1]),
        Uint8List.fromList(<int>[2]),
      ]);
      fake.log.clear();
      final pages = c.exportAllPages();
      expect(pages, hasLength(2));
      expect(fake.log, containsAllInOrder(<String>['selectPage(0)', 'exportPage', 'selectPage(1)', 'exportPage']));
    });

    test('undo becomes available after a stroke and drains on undo', () {
      final c = buildController();
      expect(c.canUndo, isFalse);
      c.onPointerDown(1, const Offset(0, 0), 1);
      c.onPointerMove(1, const Offset(3, 3), 1);
      c.onPointerUp(1);
      expect(c.canUndo, isTrue);
      c.undo();
      expect(c.canUndo, isFalse);
    });

    test('layers respect the last-visible and last-layer guards', () {
      final c = buildController();
      expect(c.layerCount, 1);
      expect(c.setLayerVisible(0, false), isFalse); // cannot hide the only layer
      c.removeLayer(0); // cannot remove the only layer
      expect(c.layerCount, 1);
      c.addLayer();
      expect(c.layerCount, 2);
    });
  });
}
