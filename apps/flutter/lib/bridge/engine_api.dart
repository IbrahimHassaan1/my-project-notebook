import 'dart:typed_data';

/// A flattened render frame, ready for [android.graphics `Canvas.drawVertices`].
///
/// [positions] is `x0, y0, x1, y1, …` in surface pixels and [colors] is one
/// `0xAARRGGBB` word per vertex; `positions.length == colors.length * 2`.
class InkFrame {
  const InkFrame(this.positions, this.colors);

  final Float32List positions;
  final Int32List colors;

  int get vertexCount => positions.length ~/ 2;
  bool get isEmpty => vertexCount == 0;

  static InkFrame get empty => InkFrame(Float32List(0), Int32List(0));
}

/// The engine surface the Flutter shell drives, expressed in pure Dart so the
/// UI and its tests never touch `dart:ffi`. [FfiInkEngine] implements this
/// over the `ink_flutter_*` C-ABI; tests inject a fake.
///
/// The contract mirrors the web shell: interaction semantics live in the
/// engine, the caller only marshals scalars and flat buffers.
abstract class EngineApi {
  // ---- session lifecycle ----
  void initShowcase(double surfaceW, double surfaceH);
  void initBlank(double surfaceW, double surfaceH);
  void resize(double surfaceW, double surfaceH);

  // ---- frame + geometry readouts ----
  /// The active page's current render frame.
  InkFrame readFrame();

  /// Plans [page] as a `w`×`h` thumbnail frame (page-manager preview).
  InkFrame readThumb(int page, double w, double h);

  /// World-space content bounds `[x, y, w, h]` of [page] (zeros if empty).
  Float64List pageBounds(int page);

  double cameraZoom();
  double cameraX();
  double cameraY();

  int objectCount();

  // ---- history ----
  bool canUndo();
  bool canRedo();
  bool undo();
  bool redo();

  // ---- pages ----
  int pageCount();
  int activePage();
  int addPage();
  bool selectPage(int index);
  int removePage(int index);
  String pageTitle(int index);

  /// Appends the page decoded from [bytes] (a `.inkp` INKF file). Returns the
  /// new page count, or `0` when the payload is rejected.
  int loadPage(Uint8List bytes);

  /// Encodes the active page as `.inkp` bytes (empty on failure).
  Uint8List exportPage();

  /// Encodes the whole session as a vector PDF (empty on failure).
  Uint8List exportPdf();

  // ---- pen / tools settings ----
  void setPen(int r, int g, int b, int a, double width);
  void setPenStyle(int cap, double dashOn, double dashOff, int smooth, double tension);
  void setEraser(double radiusPx);
  void setFillVariant(int variant);

  // ---- stroke staging ----
  int samplesCapacity();

  /// Writes `count * 3` values (`x, y, pressure` triplets, screen pixels)
  /// into the staging buffer for the next [submitStroke]/[submitErase].
  void writeStaging(Float64List xyz);

  bool submitStroke(int count);
  bool submitErase(int count);
  bool fillAt(double x, double y);

  // ---- camera ----
  void pan(double dx, double dy);
  void zoom(double factor, double anchorX, double anchorY);
  void gestureEnd();
  void resetView();

  // ---- layers ----
  int layerCount();
  int activeLayer();
  bool layerVisible(int index);
  int addLayer();
  bool selectLayer(int index);
  bool setLayerVisible(int index, bool visible);
  bool moveLayer(int index, int delta);
  int removeLayer(int index);
}
