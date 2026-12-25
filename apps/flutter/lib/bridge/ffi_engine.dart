import 'dart:convert' show utf8;
import 'dart:ffi' as ffi;
import 'dart:io' show Platform;
import 'dart:typed_data';

import 'package:ffi/ffi.dart' show malloc;

import 'engine_api.dart';

// Native <-> Dart signatures for the `ink_flutter_*` C-ABI. Pointer-returning
// exports surface as an address (`IntPtr`/`int`); the shell reads the
// engine-owned flat buffers from that address.
typedef _InitN = ffi.Uint32 Function(ffi.Double, ffi.Double);
typedef _InitD = int Function(double, double);
typedef _Void2N = ffi.Void Function(ffi.Double, ffi.Double);
typedef _Void2D = void Function(double, double);
typedef _PtrN = ffi.IntPtr Function();
typedef _PtrD = int Function();
typedef _U32N = ffi.Uint32 Function();
typedef _U32D = int Function();
typedef _DoubleN = ffi.Double Function();
typedef _DoubleD = double Function();
typedef _U32FromU32N = ffi.Uint32 Function(ffi.Uint32);
typedef _U32FromU32D = int Function(int);
typedef _PtrFromU32N = ffi.IntPtr Function(ffi.Uint32);
typedef _PtrFromU32D = int Function(int);
typedef _FillN = ffi.Uint32 Function(ffi.Double, ffi.Double);
typedef _FillD = int Function(double, double);
typedef _SetPenN = ffi.Void Function(ffi.Uint32, ffi.Uint32, ffi.Uint32, ffi.Uint32, ffi.Double);
typedef _SetPenD = void Function(int, int, int, int, double);
typedef _SetPenStyleN = ffi.Void Function(ffi.Uint32, ffi.Double, ffi.Double, ffi.Uint32, ffi.Double);
typedef _SetPenStyleD = void Function(int, double, double, int, double);
typedef _ZoomN = ffi.Void Function(ffi.Double, ffi.Double, ffi.Double);
typedef _ZoomD = void Function(double, double, double);
typedef _ThumbN = ffi.IntPtr Function(ffi.Uint32, ffi.Double, ffi.Double);
typedef _ThumbD = int Function(int, double, double);
typedef _SetVisibleN = ffi.Uint32 Function(ffi.Uint32, ffi.Uint32);
typedef _SetVisibleD = int Function(int, int);
typedef _MoveLayerN = ffi.Uint32 Function(ffi.Uint32, ffi.Int32);
typedef _MoveLayerD = int Function(int, int);
typedef _Void0N = ffi.Void Function();
typedef _Void0D = void Function();
typedef _SetEraserN = ffi.Void Function(ffi.Double);
typedef _SetEraserD = void Function(double);
typedef _SetFillVariantN = ffi.Void Function(ffi.Uint32);
typedef _SetFillVariantD = void Function(int);
typedef _LoadN = ffi.Uint32 Function(ffi.Pointer<ffi.Uint8>, ffi.IntPtr);
typedef _LoadD = int Function(ffi.Pointer<ffi.Uint8>, int);
typedef _TitleN = ffi.Uint32 Function(ffi.Uint32, ffi.Pointer<ffi.Uint8>, ffi.Uint32);
typedef _TitleD = int Function(int, ffi.Pointer<ffi.Uint8>, int);

/// [EngineApi] over the native `ink_flutter` shared library.
class FfiInkEngine implements EngineApi {
  FfiInkEngine() : _lib = _openLibrary() {
    _init = _lib.lookupFunction<_InitN, _InitD>('ink_flutter_init');
    _initBlank = _lib.lookupFunction<_InitN, _InitD>('ink_flutter_init_blank');
    _resize = _lib.lookupFunction<_Void2N, _Void2D>('ink_flutter_resize');
    _frame = _lib.lookupFunction<_PtrN, _PtrD>('ink_flutter_frame');
    _samplesPtr = _lib.lookupFunction<_PtrN, _PtrD>('ink_flutter_samples_ptr');
    _samplesCapacity = _lib.lookupFunction<_U32N, _U32D>('ink_flutter_samples_capacity');
    _strokeSubmit = _lib.lookupFunction<_U32FromU32N, _U32FromU32D>('ink_flutter_stroke_submit');
    _eraseSubmit = _lib.lookupFunction<_U32FromU32N, _U32FromU32D>('ink_flutter_erase_submit');
    _pan = _lib.lookupFunction<_Void2N, _Void2D>('ink_flutter_pan');
    _zoom = _lib.lookupFunction<_ZoomN, _ZoomD>('ink_flutter_zoom');
    _gestureEnd = _lib.lookupFunction<_Void0N, _Void0D>('ink_flutter_gesture_end');
    _resetView = _lib.lookupFunction<_Void0N, _Void0D>('ink_flutter_reset_view');
    _undo = _lib.lookupFunction<_U32N, _U32D>('ink_flutter_undo');
    _redo = _lib.lookupFunction<_U32N, _U32D>('ink_flutter_redo');
    _canUndo = _lib.lookupFunction<_U32N, _U32D>('ink_flutter_can_undo');
    _canRedo = _lib.lookupFunction<_U32N, _U32D>('ink_flutter_can_redo');
    _objectCount = _lib.lookupFunction<_U32N, _U32D>('ink_flutter_object_count');
    _cameraZoom = _lib.lookupFunction<_DoubleN, _DoubleD>('ink_flutter_camera_zoom');
    _cameraX = _lib.lookupFunction<_DoubleN, _DoubleD>('ink_flutter_camera_x');
    _cameraY = _lib.lookupFunction<_DoubleN, _DoubleD>('ink_flutter_camera_y');
    _exportPtr = _lib.lookupFunction<_PtrN, _PtrD>('ink_flutter_export_ptr');
    _exportPdf = _lib.lookupFunction<_PtrN, _PtrD>('ink_flutter_export_pdf');
    _setPen = _lib.lookupFunction<_SetPenN, _SetPenD>('ink_flutter_set_pen');
    _setPenStyle = _lib.lookupFunction<_SetPenStyleN, _SetPenStyleD>('ink_flutter_set_pen_style');
    _setEraser = _lib.lookupFunction<_SetEraserN, _SetEraserD>('ink_flutter_set_eraser');
    _setFillVariant = _lib.lookupFunction<_SetFillVariantN, _SetFillVariantD>('ink_flutter_set_fill_variant');
    _fill = _lib.lookupFunction<_FillN, _FillD>('ink_flutter_fill');
    _pageCount = _lib.lookupFunction<_U32N, _U32D>('ink_flutter_page_count');
    _activePage = _lib.lookupFunction<_U32N, _U32D>('ink_flutter_active_page');
    _pageAdd = _lib.lookupFunction<_U32N, _U32D>('ink_flutter_page_add');
    _pageSelect = _lib.lookupFunction<_U32FromU32N, _U32FromU32D>('ink_flutter_page_select');
    _pageRemove = _lib.lookupFunction<_U32FromU32N, _U32FromU32D>('ink_flutter_page_remove');
    _pageLoad = _lib.lookupFunction<_LoadN, _LoadD>('ink_flutter_page_load');
    _pageTitle = _lib.lookupFunction<_TitleN, _TitleD>('ink_flutter_page_title');
    _thumb = _lib.lookupFunction<_ThumbN, _ThumbD>('ink_flutter_thumb');
    _pageBounds = _lib.lookupFunction<_PtrFromU32N, _PtrFromU32D>('ink_flutter_page_bounds');
    _layerCount = _lib.lookupFunction<_U32N, _U32D>('ink_flutter_layer_count');
    _layerActive = _lib.lookupFunction<_U32N, _U32D>('ink_flutter_layer_active');
    _layerVisible = _lib.lookupFunction<_U32FromU32N, _U32FromU32D>('ink_flutter_layer_visible');
    _layerAdd = _lib.lookupFunction<_U32N, _U32D>('ink_flutter_layer_add');
    _layerSelect = _lib.lookupFunction<_U32FromU32N, _U32FromU32D>('ink_flutter_layer_select');
    _layerSetVisible = _lib.lookupFunction<_SetVisibleN, _SetVisibleD>('ink_flutter_layer_set_visible');
    _layerMove = _lib.lookupFunction<_MoveLayerN, _MoveLayerD>('ink_flutter_layer_move');
    _layerRemove = _lib.lookupFunction<_U32FromU32N, _U32FromU32D>('ink_flutter_layer_remove');
  }

  final ffi.DynamicLibrary _lib;

  late final _InitD _init;
  late final _InitD _initBlank;
  late final _Void2D _resize;
  late final _PtrD _frame;
  late final _PtrD _samplesPtr;
  late final _U32D _samplesCapacity;
  late final _U32FromU32D _strokeSubmit;
  late final _U32FromU32D _eraseSubmit;
  late final _Void2D _pan;
  late final _ZoomD _zoom;
  late final void Function() _gestureEnd;
  late final void Function() _resetView;
  late final _U32D _undo;
  late final _U32D _redo;
  late final _U32D _canUndo;
  late final _U32D _canRedo;
  late final _U32D _objectCount;
  late final _DoubleD _cameraZoom;
  late final _DoubleD _cameraX;
  late final _DoubleD _cameraY;
  late final _PtrD _exportPtr;
  late final _PtrD _exportPdf;
  late final _SetPenD _setPen;
  late final _SetPenStyleD _setPenStyle;
  late final void Function(double) _setEraser;
  late final void Function(int) _setFillVariant;
  late final _FillD _fill;
  late final _U32D _pageCount;
  late final _U32D _activePage;
  late final _U32D _pageAdd;
  late final _U32FromU32D _pageSelect;
  late final _U32FromU32D _pageRemove;
  late final _LoadD _pageLoad;
  late final _TitleD _pageTitle;
  late final _ThumbD _thumb;
  late final _PtrFromU32D _pageBounds;
  late final _U32D _layerCount;
  late final _U32D _layerActive;
  late final _U32FromU32D _layerVisible;
  late final _U32D _layerAdd;
  late final _U32FromU32D _layerSelect;
  late final _SetVisibleD _layerSetVisible;
  late final _MoveLayerD _layerMove;
  late final _U32FromU32D _layerRemove;

  @override
  void initShowcase(double w, double h) => _init(w, h);
  @override
  void initBlank(double w, double h) => _initBlank(w, h);
  @override
  void resize(double w, double h) => _resize(w, h);

  @override
  InkFrame readFrame() => _unpackFrame(_frame());
  @override
  InkFrame readThumb(int page, double w, double h) => _unpackFrame(_thumb(page, w, h));

  @override
  Float64List pageBounds(int page) {
    final addr = _pageBounds(page);
    if (addr == 0) return Float64List(4);
    final p = ffi.Pointer<ffi.Double>.fromAddress(addr);
    return Float64List(4)
      ..[0] = p[0]
      ..[1] = p[1]
      ..[2] = p[2]
      ..[3] = p[3];
  }

  @override
  double cameraZoom() => _cameraZoom();
  @override
  double cameraX() => _cameraX();
  @override
  double cameraY() => _cameraY();
  @override
  int objectCount() => _objectCount();

  @override
  bool canUndo() => _canUndo() != 0;
  @override
  bool canRedo() => _canRedo() != 0;
  @override
  bool undo() => _undo() != 0;
  @override
  bool redo() => _redo() != 0;

  @override
  int pageCount() => _pageCount();
  @override
  int activePage() => _activePage();
  @override
  int addPage() => _pageAdd();
  @override
  bool selectPage(int index) => _pageSelect(index) != 0;
  @override
  int removePage(int index) => _pageRemove(index);

  @override
  String pageTitle(int index) {
    final len = _pageTitle(index, ffi.nullptr, 0);
    if (len == 0) return '';
    final buf = malloc<ffi.Uint8>(len);
    try {
      _pageTitle(index, buf, len);
      final bytes = Uint8List(len);
      for (var i = 0; i < len; i++) {
        bytes[i] = buf[i];
      }
      return utf8.decode(bytes);
    } finally {
      malloc.free(buf);
    }
  }

  @override
  int loadPage(Uint8List bytes) {
    if (bytes.isEmpty) return 0;
    final ptr = malloc<ffi.Uint8>(bytes.length);
    try {
      for (var i = 0; i < bytes.length; i++) {
        ptr[i] = bytes[i];
      }
      return _pageLoad(ptr, bytes.length);
    } finally {
      malloc.free(ptr);
    }
  }

  @override
  Uint8List exportPage() => _readSizedBuffer(_exportPtr());
  @override
  Uint8List exportPdf() => _readSizedBuffer(_exportPdf());

  @override
  void setPen(int r, int g, int b, int a, double width) => _setPen(r, g, b, a, width);
  @override
  void setPenStyle(int cap, double dashOn, double dashOff, int smooth, double tension) =>
      _setPenStyle(cap, dashOn, dashOff, smooth, tension);
  @override
  void setEraser(double radiusPx) => _setEraser(radiusPx);
  @override
  void setFillVariant(int variant) => _setFillVariant(variant);

  @override
  int samplesCapacity() => _samplesCapacity();

  @override
  void writeStaging(Float64List xyz) {
    final ptr = ffi.Pointer<ffi.Double>.fromAddress(_samplesPtr());
    for (var i = 0; i < xyz.length; i++) {
      ptr[i] = xyz[i];
    }
  }

  @override
  bool submitStroke(int count) => _strokeSubmit(count) != 0;
  @override
  bool submitErase(int count) => _eraseSubmit(count) != 0;
  @override
  bool fillAt(double x, double y) => _fill(x, y) != 0;

  @override
  void pan(double dx, double dy) => _pan(dx, dy);
  @override
  void zoom(double factor, double anchorX, double anchorY) => _zoom(factor, anchorX, anchorY);
  @override
  void gestureEnd() => _gestureEnd();
  @override
  void resetView() => _resetView();

  @override
  int layerCount() => _layerCount();
  @override
  int activeLayer() => _layerActive();
  @override
  bool layerVisible(int index) => _layerVisible(index) != 0;
  @override
  int addLayer() => _layerAdd();
  @override
  bool selectLayer(int index) => _layerSelect(index) != 0;
  @override
  bool setLayerVisible(int index, bool visible) => _layerSetVisible(index, visible ? 1 : 0) != 0;
  @override
  bool moveLayer(int index, int delta) => _layerMove(index, delta) != 0;
  @override
  int removeLayer(int index) => _layerRemove(index);

  /// Reads the `[byte_len u32][bytes…]` export buffer at [addr] into an owned
  /// copy. Returns empty when the pointer is null.
  static Uint8List _readSizedBuffer(int addr) {
    if (addr == 0) return Uint8List(0);
    final base = ffi.Pointer<ffi.Uint8>.fromAddress(addr);
    final len = base.cast<ffi.Uint32>()[0];
    if (len == 0) return Uint8List(0);
    final data = base + 4;
    final out = Uint8List(len);
    for (var i = 0; i < len; i++) {
      out[i] = data[i];
    }
    return out;
  }
}

/// De-interleaves the packed frame at [addr] (`[vertex_count][triangle_count]`
/// header + six `f32` per vertex `x, y, r, g, b, a`) into the arrays
/// [Canvas.drawVertices] wants. This is the single per-frame copy.
InkFrame _unpackFrame(int addr) {
  if (addr == 0) return InkFrame.empty;
  final header = ffi.Pointer<ffi.Uint32>.fromAddress(addr);
  final vertexCount = header[0];
  if (vertexCount == 0) return InkFrame.empty;
  final floats = (header + 2).cast<ffi.Float>();
  final positions = Float32List(vertexCount * 2);
  final colors = Int32List(vertexCount);
  for (var v = 0; v < vertexCount; v++) {
    final b = v * 6;
    positions[v * 2] = floats[b];
    positions[v * 2 + 1] = floats[b + 1];
    colors[v] = _rgbaToArgb(floats[b + 2], floats[b + 3], floats[b + 4], floats[b + 5]);
  }
  return InkFrame(positions, colors);
}

int _rgbaToArgb(double r, double g, double b, double a) {
  final aa = _byte(a);
  final rr = _byte(r);
  final gg = _byte(g);
  final bb = _byte(b);
  return (aa << 24) | (rr << 16) | (gg << 8) | bb;
}

int _byte(double channel) => (channel.clamp(0.0, 1.0) * 255).round();

/// Opens the native engine library for the current platform.
ffi.DynamicLibrary _openLibrary() {
  if (Platform.isAndroid) {
    return ffi.DynamicLibrary.open('libink_flutter.so');
  }
  if (Platform.isWindows) {
    for (final candidate in _windowsCandidates()) {
      try {
        return ffi.DynamicLibrary.open(candidate);
      } catch (_) {
        // Try the next candidate.
      }
    }
    throw StateError(
      'Could not find ink_flutter.dll. Build it with '
      'apps/flutter/tool/build_engine.ps1 (or set INK_FLUTTER_LIB).',
    );
  }
  throw UnimplementedError('No ink_flutter library for ${Platform.operatingSystem}');
}

List<String> _windowsCandidates() {
  final override = Platform.environment['INK_FLUTTER_LIB'];
  final exeDir = _dirOf(Platform.resolvedExecutable);
  return <String>[
    if (override != null && override.isNotEmpty) override,
    'ink_flutter.dll',
    '$exeDir\\ink_flutter.dll',
  ];
}

String _dirOf(String path) {
  final index = path.lastIndexOf(RegExp(r'[\\/]'));
  return index < 0 ? '.' : path.substring(0, index);
}
