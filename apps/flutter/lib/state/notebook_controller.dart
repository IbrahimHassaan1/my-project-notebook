import 'dart:ui' show Offset;

import 'package:flutter/foundation.dart';

import '../bridge/engine_api.dart';
import '../canvas/hershey_font.dart' show InkPoint;
import '../model/paper.dart';

/// The working tool set the engine exposes today (rotate and node editing stay
/// engine-only, exactly as on the web demo, so they are not offered).
enum InkTool { pen, eraser, fill, hand }

/// Owns the engine session and all shell-side interaction state. Pure Dart
/// against [EngineApi] so it can be driven headless by a fake bridge in tests.
class NotebookController extends ChangeNotifier {
  NotebookController({
    required this.engine,
    required double surfaceWidth,
    required double surfaceHeight,
    bool showcase = false,
  })  : surfaceWidth = surfaceWidth,
        surfaceHeight = surfaceHeight {
    if (showcase) {
      engine.initShowcase(surfaceWidth, surfaceHeight);
    } else {
      engine.initBlank(surfaceWidth, surfaceHeight);
    }
    applyPen();
    refreshFrame();
  }

  final EngineApi engine;

  double surfaceWidth;
  double surfaceHeight;

  InkTool tool = InkTool.pen;

  // ---- pen settings (Dart truth, pushed to the engine via [applyPen]) ----
  int penRed = 30;
  int penGreen = 32;
  int penBlue = 48;
  int penAlpha = 255;
  double penWidth = 2.5;
  int cap = 1; // 0 butt, 1 round, 2 square
  double dashOn = 0;
  double dashOff = 0;
  int smooth = 0; // 0 = engine default
  double tension = 1.0;
  double eraserRadius = 18;
  int fillVariant = 0;

  // ---- paper (pure shell state, like the web demo) ----
  Ruling ruling = Ruling.ruled;
  int sheetIndex = 0;

  InkFrame _frame = InkFrame.empty;
  InkFrame get frame => _frame;

  /// Bumped on every frame rebuild so painters can decide to repaint.
  int _version = 0;
  int get version => _version;

  // ---- live stroke preview ----
  final List<Offset> _live = <Offset>[];
  final List<double> _livePressure = <double>[];
  List<Offset> get livePoints => List<Offset>.unmodifiable(_live);
  List<double> get livePressures => List<double>.unmodifiable(_livePressure);

  // ---- pointer / gesture tracking ----
  final Map<int, Offset> _pointers = <int, Offset>{};
  int? _drawId;
  double _lastPinchDistance = 0;

  // ---- camera readouts (engine is the source of truth) ----
  double get zoom => engine.cameraZoom();
  double get centerX => engine.cameraX();
  double get centerY => engine.cameraY();
  bool get canUndo => engine.canUndo();
  bool get canRedo => engine.canRedo();
  int get objectCount => engine.objectCount();

  SheetPreset get sheet => kSheets[sheetIndex % kSheets.length];

  void resize(double width, double height) {
    surfaceWidth = width;
    surfaceHeight = height;
    engine.resize(width, height);
    refreshFrame();
  }

  void refreshFrame() {
    _frame = engine.readFrame();
    _version += 1;
    notifyListeners();
  }

  void setTool(InkTool next) {
    if (tool == next) return;
    _cancelLive();
    tool = next;
    notifyListeners();
  }

  /// Pushes the current pen/eraser/fill settings into the engine.
  void applyPen() {
    engine.setPen(penRed, penGreen, penBlue, penAlpha, penWidth);
    engine.setPenStyle(cap, dashOn, dashOff, smooth, tension);
    engine.setEraser(eraserRadius);
    engine.setFillVariant(fillVariant);
  }

  /// Applies the current pen settings and repaints (the live-preview stroke
  /// colour/width reads them), for the settings sheet.
  void applyPenAndNotify() {
    applyPen();
    notifyListeners();
  }

  // ---------------------------------------------------------------------------
  // Pointer input (screen-space; the engine converts to world internally).
  // ---------------------------------------------------------------------------

  void onPointerDown(int id, Offset position, double pressure) {
    _pointers[id] = position;
    if (tool == InkTool.fill) {
      if (engine.fillAt(position.dx, position.dy)) {
        refreshFrame();
      }
      return;
    }
    if (tool == InkTool.hand) {
      if (_pointers.length == 2) _lastPinchDistance = _pinchDistance();
      return;
    }
    // Pen / eraser: the first pointer owns the stroke; extras are ignored.
    if (_drawId == null) {
      _drawId = id;
      _live
        ..clear()
        ..add(position);
      _livePressure
        ..clear()
        ..add(pressure);
      notifyListeners();
    }
  }

  void onPointerMove(int id, Offset position, double pressure) {
    final previous = _pointers[id];
    if (previous == null) return;
    _pointers[id] = position;

    if (tool == InkTool.fill) return;

    if (tool == InkTool.hand) {
      if (_pointers.length >= 2) {
        final distance = _pinchDistance();
        if (_lastPinchDistance > 0 && distance > 0) {
          final mid = _pinchMidpoint();
          engine.zoom(distance / _lastPinchDistance, mid.dx, mid.dy);
          refreshFrame();
        }
        _lastPinchDistance = distance;
      } else {
        engine.pan(position.dx - previous.dx, position.dy - previous.dy);
        refreshFrame();
      }
      return;
    }

    if (id == _drawId && _live.length < engine.samplesCapacity()) {
      _live.add(position);
      _livePressure.add(pressure);
      notifyListeners();
    }
  }

  void onPointerUp(int id) {
    _pointers.remove(id);
    if (tool == InkTool.fill) return;
    if (tool == InkTool.hand) {
      if (_pointers.length < 2) {
        _lastPinchDistance = 0;
        engine.gestureEnd();
      }
      return;
    }
    if (id == _drawId) {
      _submitLive();
      _drawId = null;
    }
  }

  /// Desktop zoom buttons route through here (touch uses a pinch gesture).
  void zoomBy(double factor) {
    engine.zoom(factor, surfaceWidth / 2, surfaceHeight / 2);
    engine.gestureEnd();
    refreshFrame();
  }

  void resetView() {
    engine.resetView();
    refreshFrame();
  }

  void _submitLive() {
    final points = List<Offset>.from(_live);
    final pressures = List<double>.from(_livePressure);
    _cancelLive();
    if (points.isEmpty) return;
    final count = points.length;
    final staging = Float64List(count * 3);
    for (var i = 0; i < count; i++) {
      staging[i * 3] = points[i].dx;
      staging[i * 3 + 1] = points[i].dy;
      staging[i * 3 + 2] = pressures[i];
    }
    engine.writeStaging(staging);
    if (tool == InkTool.eraser) {
      engine.submitErase(count);
    } else {
      engine.submitStroke(count);
    }
    refreshFrame();
  }

  void _cancelLive() {
    _live.clear();
    _livePressure.clear();
    notifyListeners();
  }

  /// Submits programmatic pen strokes given in screen-space pixels (each
  /// stroke is a polyline of [InkPoint]s carrying a position and a normalized
  /// pen pressure). Used by features like handwriting rendering that draw
  /// without a pointer. Uses the currently applied pen settings, or [widthPx]
  /// as the base stroke width when given (restored afterwards).
  void addInkStrokes(List<List<InkPoint>> strokes, {double? widthPx}) {
    if (strokes.isEmpty) return;
    applyPen();
    if (widthPx != null) {
      engine.setPen(penRed, penGreen, penBlue, penAlpha, widthPx);
    }
    var submitted = false;
    for (final stroke in strokes) {
      final count = stroke.length;
      if (count < 2 || count > engine.samplesCapacity()) continue;
      final staging = Float64List(count * 3);
      for (var i = 0; i < count; i++) {
        staging[i * 3] = stroke[i].pos.dx;
        staging[i * 3 + 1] = stroke[i].pos.dy;
        staging[i * 3 + 2] = stroke[i].pressure;
      }
      engine.writeStaging(staging);
      if (engine.submitStroke(count)) submitted = true;
    }
    if (widthPx != null) applyPen(); // restore the user's pen settings
    if (submitted) refreshFrame();
  }

  double _pinchDistance() {
    final values = _pointers.values.toList();
    if (values.length < 2) return 0;
    return (values[0] - values[1]).distance;
  }

  Offset _pinchMidpoint() {
    final values = _pointers.values.toList();
    if (values.length < 2) return Offset.zero;
    return Offset(
      (values[0].dx + values[1].dx) / 2,
      (values[0].dy + values[1].dy) / 2,
    );
  }

  // ---------------------------------------------------------------------------
  // History.
  // ---------------------------------------------------------------------------

  void undo() {
    if (engine.undo()) refreshFrame();
  }

  void redo() {
    if (engine.redo()) refreshFrame();
  }

  // ---------------------------------------------------------------------------
  // Pages.
  // ---------------------------------------------------------------------------

  int get pageCount => engine.pageCount();
  int get activePage => engine.activePage();
  String pageTitle(int index) => engine.pageTitle(index);

  void addPage() {
    engine.addPage();
    applyPen();
    refreshFrame();
  }

  void selectPage(int index) {
    if (engine.selectPage(index)) refreshFrame();
  }

  void removePage(int index) {
    if (engine.removePage(index) != 0) refreshFrame();
  }

  /// Rebuilds the session from saved page bytes (open flow): a blank seed page
  /// plus one loaded page per entry, then the seed is dropped.
  void openPages(List<Uint8List> pageBytes) {
    engine.initBlank(surfaceWidth, surfaceHeight);
    for (final bytes in pageBytes) {
      engine.loadPage(bytes);
    }
    if (pageBytes.isNotEmpty) engine.removePage(0);
    applyPen();
    refreshFrame();
  }

  /// Encodes every page (in order) as `.inkp` bytes for saving, restoring the
  /// originally active page afterwards.
  List<Uint8List> exportAllPages() {
    final restore = engine.activePage();
    final pages = <Uint8List>[];
    for (var index = 0; index < engine.pageCount(); index++) {
      engine.selectPage(index);
      pages.add(engine.exportPage());
    }
    engine.selectPage(restore);
    return pages;
  }

  Uint8List exportPdf() => engine.exportPdf();

  // ---------------------------------------------------------------------------
  // Layers.
  // ---------------------------------------------------------------------------

  int get layerCount => engine.layerCount();
  int get activeLayer => engine.activeLayer();
  bool layerVisible(int index) => engine.layerVisible(index);

  void addLayer() {
    engine.addLayer();
    refreshFrame();
  }

  void selectLayer(int index) {
    if (engine.selectLayer(index)) refreshFrame();
  }

  /// Returns `false` when the engine refuses (last visible layer / unknown).
  bool setLayerVisible(int index, bool visible) {
    final ok = engine.setLayerVisible(index, visible);
    if (ok) refreshFrame();
    return ok;
  }

  void moveLayer(int index, int delta) {
    if (engine.moveLayer(index, delta)) refreshFrame();
  }

  void removeLayer(int index) {
    if (engine.removeLayer(index) != 0) refreshFrame();
  }

  void setPaper({Ruling? nextRuling, int? nextSheet}) {
    if (nextRuling != null) ruling = nextRuling;
    if (nextSheet != null) sheetIndex = nextSheet;
    notifyListeners();
  }
}
