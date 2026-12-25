import 'dart:typed_data';

import 'package:inkfinity_flutter/bridge/engine_api.dart';

/// A pure-Dart [EngineApi] that records calls and models just enough engine
/// behaviour for the controller's interaction state machine to be exercised
/// headless — no `dart:ffi`, no native library.
class FakeEngineApi implements EngineApi {
  final List<String> log = <String>[];

  int pages = 1;
  int active = 0;
  int layers = 1;
  int activeLayerIndex = 0;
  int historyDepth = 0;
  int strokesSubmitted = 0;
  int erasesSubmitted = 0;
  int gestureEnds = 0;
  int penApplied = 0;
  int lastStrokeCount = 0;
  int lastStagingLength = 0;
  double zoomLevel = 1;
  double camX = 0;
  double camY = 0;

  /// When set, [loadPage] rejects the payload (mirrors a corrupt `.inkp`).
  bool rejectNextLoad = false;

  final List<Uint8List> _pageBytes = <Uint8List>[];

  void _see(String call) => log.add(call);

  @override
  void initShowcase(double surfaceW, double surfaceH) {
    _see('initShowcase');
    pages = 1;
    active = 0;
  }

  @override
  void initBlank(double surfaceW, double surfaceH) {
    _see('initBlank');
    pages = 1;
    active = 0;
    _pageBytes.clear();
  }

  @override
  void resize(double surfaceW, double surfaceH) => _see('resize');

  @override
  InkFrame readFrame() {
    _see('readFrame');
    return InkFrame(Float32List(0), Int32List(0));
  }

  @override
  InkFrame readThumb(int page, double w, double h) => InkFrame(Float32List(0), Int32List(0));

  @override
  Float64List pageBounds(int page) => Float64List(4);

  @override
  double cameraZoom() => zoomLevel;
  @override
  double cameraX() => camX;
  @override
  double cameraY() => camY;

  @override
  int objectCount() => strokesSubmitted;

  @override
  bool canUndo() => historyDepth > 0;
  @override
  bool canRedo() => false;
  @override
  bool undo() {
    if (historyDepth == 0) return false;
    historyDepth -= 1;
    return true;
  }

  @override
  bool redo() => false;

  @override
  int pageCount() => pages;
  @override
  int activePage() => active;
  @override
  int addPage() {
    _see('addPage');
    pages += 1;
    active = pages - 1;
    _pageBytes.add(Uint8List(0));
    return pages;
  }

  @override
  bool selectPage(int index) {
    _see('selectPage($index)');
    if (index < 0 || index >= pages) return false;
    active = index;
    return true;
  }

  @override
  int removePage(int index) {
    _see('removePage($index)');
    if (pages <= 1) return 0;
    pages -= 1;
    if (active >= pages) active = pages - 1;
    return pages;
  }

  @override
  String pageTitle(int index) => 'Page ${index + 1}';

  @override
  int loadPage(Uint8List bytes) {
    _see('loadPage');
    if (rejectNextLoad || bytes.isEmpty) {
      rejectNextLoad = false;
      return 0;
    }
    pages += 1;
    active = pages - 1;
    _pageBytes.add(bytes);
    return pages;
  }

  @override
  Uint8List exportPage() {
    _see('exportPage');
    return Uint8List.fromList('page-$active'.codeUnits);
  }

  @override
  Uint8List exportPdf() => Uint8List.fromList(<int>[0x50, 0x44, 0x46]);

  @override
  void setPen(int r, int g, int b, int a, double width) => _see('setPen');
  @override
  void setPenStyle(int cap, double dashOn, double dashOff, int smooth, double tension) {}
  @override
  void setEraser(double radiusPx) {}
  @override
  void setFillVariant(int variant) {}

  @override
  int samplesCapacity() => 512;

  @override
  void writeStaging(Float64List xyz) {
    _see('writeStaging');
    lastStagingLength = xyz.length;
  }

  @override
  bool submitStroke(int count) {
    _see('submitStroke($count)');
    strokesSubmitted += 1;
    historyDepth += 1;
    lastStrokeCount = count;
    return true;
  }

  @override
  bool submitErase(int count) {
    _see('submitErase($count)');
    erasesSubmitted += 1;
    historyDepth += 1;
    lastStrokeCount = count;
    return true;
  }

  @override
  bool fillAt(double x, double y) {
    _see('fillAt');
    historyDepth += 1;
    return true;
  }

  @override
  void pan(double dx, double dy) {
    _see('pan');
    camX += dx;
    camY += dy;
  }

  @override
  void zoom(double factor, double anchorX, double anchorY) {
    _see('zoom');
    zoomLevel *= factor;
  }

  @override
  void gestureEnd() {
    _see('gestureEnd');
    gestureEnds += 1;
  }

  @override
  void resetView() {
    _see('resetView');
    zoomLevel = 1;
    camX = 0;
    camY = 0;
  }

  @override
  int layerCount() => layers;
  @override
  int activeLayer() => activeLayerIndex;
  @override
  bool layerVisible(int index) => true;
  @override
  int addLayer() {
    layers += 1;
    activeLayerIndex = layers - 1;
    return layers;
  }

  @override
  bool selectLayer(int index) {
    if (index < 0 || index >= layers) return false;
    activeLayerIndex = index;
    return true;
  }

  @override
  bool setLayerVisible(int index, bool visible) {
    if (index < 0 || index >= layers) return false;
    if (!visible && layers == 1) return false; // never hide the last one
    return true;
  }

  @override
  bool moveLayer(int index, int delta) {
    final to = index + delta;
    return to >= 0 && to < layers;
  }

  @override
  int removeLayer(int index) {
    if (layers <= 1 || index < 0 || index >= layers) return 0;
    layers -= 1;
    if (activeLayerIndex >= layers) activeLayerIndex = layers - 1;
    return layers;
  }
}
