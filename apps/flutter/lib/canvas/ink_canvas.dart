import 'dart:ui' as ui;

import 'package:flutter/widgets.dart';

import '../model/paper.dart';
import '../state/notebook_controller.dart';

/// Paints the three shell layers, bottom-up: world-anchored paper ruling, the
/// engine's triangle-soup frame, and the in-progress stroke preview.
class InkCanvasPainter extends CustomPainter {
  InkCanvasPainter(this._c) : super(repaint: _c);

  final NotebookController _c;

  static const Color _rulingInk = Color.fromRGBO(70, 90, 120, 0.18);

  @override
  void paint(Canvas canvas, Size size) {
    _paintPaper(canvas, size);
    _paintInk(canvas);
    _paintLive(canvas);
  }

  void _paintPaper(Canvas canvas, Size size) {
    canvas.drawRect(Offset.zero & size, Paint()..color = _c.sheet.color);
    if (_c.ruling == Ruling.blank) return;
    final geometry = rulingGeometry(_c.ruling);
    final zoom = _c.zoom;
    final centerX = _c.centerX;
    final centerY = _c.centerY;
    if (zoom <= 0) return;

    final ruling = Paint()
      ..color = _rulingInk
      ..strokeWidth = 1.0
      ..isAntiAlias = true;

    // Visible world rect for the current camera.
    final worldTop = (0 - size.height / 2) / zoom + centerY;
    final worldBottom = (size.height - size.height / 2) / zoom + centerY;
    final worldLeft = (0 - size.width / 2) / zoom + centerX;
    final worldRight = (size.width - size.width / 2) / zoom + centerX;

    if (geometry.linePitch > 0) {
      _horizontalLines(canvas, ruling, geometry.linePitch, worldTop, worldBottom, zoom, size);
    }
    if (geometry.columnPitch > 0) {
      _verticalLines(canvas, ruling, geometry.columnPitch, worldLeft, worldRight, zoom, size);
    }
    if (geometry.staffLines > 0) {
      _staves(canvas, ruling, geometry, worldTop, worldBottom, zoom, size);
    }
  }

  void _horizontalLines(
    Canvas canvas,
    Paint paint,
    double pitch,
    double worldTop,
    double worldBottom,
    double zoom,
    Size size,
  ) {
    final first = (worldTop / pitch).floorToDouble();
    final last = (worldBottom / pitch).ceilToDouble();
    for (var k = first; k <= last; k += 1) {
      final screenY = (k * pitch - _c.centerY) * zoom + size.height / 2;
      canvas.drawLine(Offset(0, screenY), Offset(size.width, screenY), paint);
    }
  }

  void _verticalLines(
    Canvas canvas,
    Paint paint,
    double pitch,
    double worldLeft,
    double worldRight,
    double zoom,
    Size size,
  ) {
    final first = (worldLeft / pitch).floorToDouble();
    final last = (worldRight / pitch).ceilToDouble();
    for (var k = first; k <= last; k += 1) {
      final screenX = (k * pitch - _c.centerX) * zoom + size.width / 2;
      canvas.drawLine(Offset(screenX, 0), Offset(screenX, size.height), paint);
    }
  }

  void _staves(
    Canvas canvas,
    Paint paint,
    RulingGeometry geometry,
    double worldTop,
    double worldBottom,
    double zoom,
    Size size,
  ) {
    final firstPeriod = (worldTop / geometry.staffPeriod).floorToDouble();
    final lastPeriod = (worldBottom / geometry.staffPeriod).ceilToDouble();
    for (var period = firstPeriod; period <= lastPeriod; period += 1) {
      final base = period * geometry.staffPeriod;
      for (var line = 0; line < geometry.staffLines; line += 1) {
        final worldY = base + line * geometry.staffPitch;
        final screenY = (worldY - _c.centerY) * zoom + size.height / 2;
        canvas.drawLine(Offset(0, screenY), Offset(size.width, screenY), paint);
      }
    }
  }

  void _paintInk(Canvas canvas) {
    final frame = _c.frame;
    if (frame.isEmpty) return;
    // Flutter 3.44's Canvas.drawVertices takes a Vertices object built from
    // Offset/Color lists; the flat frame -> typed lists conversion is the
    // single per-frame copy the engine contract allows.
    final source = frame.positions;
    final colors = frame.colors;
    final positions = <Offset>[];
    final paintColors = <Color>[];
    for (var i = 0; i < colors.length; i += 1) {
      positions.add(Offset(source[i * 2], source[i * 2 + 1]));
      paintColors.add(Color(colors[i]));
    }
    final vertices = ui.Vertices(
      ui.VertexMode.triangles,
      positions,
      colors: paintColors,
    );
    canvas.drawVertices(vertices, ui.BlendMode.srcOver, ui.Paint());
    vertices.dispose();
  }

  void _paintLive(Canvas canvas) {
    final points = _c.livePoints;
    if (points.isEmpty) return;
    final preview = Paint()
      ..color = Color.fromRGBO(_c.penRed, _c.penGreen, _c.penBlue, (_c.penAlpha / 255) * 0.75)
      ..style = PaintingStyle.stroke
      ..strokeWidth = (_c.penWidth * _c.zoom).clamp(1.0, 4096.0)
      ..strokeCap = ui.StrokeCap.round
      ..strokeJoin = ui.StrokeJoin.round
      ..isAntiAlias = true;
    if (points.length == 1) {
      canvas.drawCircle(points.first, preview.strokeWidth / 2, preview..style = PaintingStyle.fill);
      return;
    }
    final path = Path()..moveTo(points.first.dx, points.first.dy);
    for (final point in points.skip(1)) {
      path.lineTo(point.dx, point.dy);
    }
    canvas.drawPath(path, preview);
  }

  @override
  bool shouldRepaint(covariant InkCanvasPainter oldDelegate) => true;
}

/// Fills its box with the canvas and routes pointer events to [controller].
/// When [captureKey] is supplied, the painted surface is wrapped in a
/// [RepaintBoundary] so the host can rasterize the page to PNG (used by the
/// handwriting-corrector agent), without changing anything about input routing.
class InkCanvas extends StatelessWidget {
  const InkCanvas({required this.controller, this.captureKey, super.key});

  final NotebookController controller;
  final GlobalKey? captureKey;

  @override
  Widget build(BuildContext context) {
    return LayoutBuilder(
      builder: (context, constraints) {
        final size = Size(constraints.maxWidth, constraints.maxHeight);
        _syncSurface(size);
        return Listener(
          behavior: HitTestBehavior.opaque,
          onPointerDown: (event) => controller.onPointerDown(
            event.pointer,
            event.localPosition,
            _pressure(event),
          ),
          onPointerMove: (event) => controller.onPointerMove(
            event.pointer,
            event.localPosition,
            _pressure(event),
          ),
          onPointerUp: (event) => controller.onPointerUp(event.pointer),
          onPointerCancel: (event) => controller.onPointerUp(event.pointer),
          child: RepaintBoundary(
            key: captureKey,
            child: CustomPaint(
              size: size,
              painter: InkCanvasPainter(controller),
            ),
          ),
        );
      },
    );
  }

  /// Keeps the engine surface in step with the layout box, off the build pass
  /// (resizing rebuilds the frame, which would dirty the widget mid-build).
  void _syncSurface(Size size) {
    if ((size.width - controller.surfaceWidth).abs() < 0.5 &&
        (size.height - controller.surfaceHeight).abs() < 0.5) {
      return;
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      controller.resize(size.width, size.height);
    });
  }

  static double _pressure(PointerEvent event) => event.pressure > 0 ? event.pressure : 1.0;
}
