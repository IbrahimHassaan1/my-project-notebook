import 'dart:math' as math;
import 'dart:ui' show Offset;

/// A compact **multi-stroke handwriting** vector font used to re-write
/// recognized words on the canvas as if written by hand.
///
/// Geometry: every glyph is a *list of strokes*; each stroke is a flat list of
/// `[x0, y0, x1, y1, ...]` control coordinates in font units. A new stroke in
/// the list means the pen **lifts and moves** before drawing it, which is what
/// makes multi-stroke letters (H, T, K, R, A, X, Y, digits, ...) read as
/// handwriting instead of collapsing into a single connected zig-zag. The
/// coordinate frame has the origin at the top-left, y growing downwards, a cap
/// height of 15 units, and most letters about 8 units wide.
///
/// Rendering turns the stick control points into natural handwriting: each
/// stroke is resampled through a Catmull-Rom spline (smooth, not angular),
/// given a slight rightward slant and organic jitter, and carries **variable
/// pen pressure** — thick on downstrokes, thin on upstrokes, tapering where
/// the pen lifts — so the result reads as inked hand printing rather than a
/// monoline skeleton.
///
/// Data: hand-authored capitals (A-Z, 0-9, punctuation). Lowercase falls back
/// to capitals via [textToStrokes].

const int _capHeight = 15;
const int _gap = 3;
const int _spaceAdvance = 8;

/// One sampled pen point: a canvas position plus normalized pen pressure
/// (0..1), used for the inky thick-downstroke / thin-upstroke look.
class InkPoint {
  const InkPoint(this.pos, this.pressure);
  final Offset pos;
  final double pressure;
}

const Map<String, List<List<double>>> _glyphs = <String, List<List<double>>>{
  ' ': <List<double>>[],
  'A': <List<double>>[
    <double>[0, 15, 4, 0, 8, 15],
    <double>[1.6, 8, 6.4, 8],
  ],
  'B': <List<double>>[
    <double>[1, 0, 1, 15],
    <double>[1, 0, 5, 0, 7, 2, 7, 5, 5, 7, 1, 7],
    <double>[1, 7, 5, 7, 7, 9, 7, 13, 5, 15, 1, 15],
  ],
  'C': <List<double>>[
    <double>[8, 2, 6, 0.5, 3, 0.5, 1, 3, 1, 12, 3, 14.5, 6, 14.5, 8, 13],
  ],
  'D': <List<double>>[
    <double>[1, 0, 1, 15],
    <double>[1, 0, 5, 0, 7, 3, 7, 12, 5, 15, 1, 15],
  ],
  'E': <List<double>>[
    <double>[8, 0, 1, 0, 1, 15, 8, 15],
    <double>[1, 7, 6, 7],
  ],
  'F': <List<double>>[
    <double>[8, 0, 1, 0, 1, 15],
    <double>[1, 7, 6, 7],
  ],
  'G': <List<double>>[
    <double>[8, 2, 6, 0.5, 3, 0.5, 1, 3, 1, 12, 3, 14.5, 6, 14.5, 8, 12, 8, 8, 5, 8],
  ],
  'H': <List<double>>[
    <double>[1, 0, 1, 15],
    <double>[8, 0, 8, 15],
    <double>[1, 7, 8, 7],
  ],
  'I': <List<double>>[
    <double>[3, 0, 6, 0],
    <double>[4.5, 0, 4.5, 15],
    <double>[3, 15, 6, 15],
  ],
  'J': <List<double>>[
    <double>[7, 0, 7, 12, 5, 14.5, 2.5, 14.5, 1, 12],
  ],
  'K': <List<double>>[
    <double>[1, 0, 1, 15],
    <double>[8, 0, 1, 7.5],
    <double>[3.5, 5.5, 8, 15],
  ],
  'L': <List<double>>[
    <double>[1, 0, 1, 15, 8, 15],
  ],
  'M': <List<double>>[
    <double>[1, 15, 1, 0, 4.5, 8, 8, 0, 8, 15],
  ],
  'N': <List<double>>[
    <double>[1, 15, 1, 0, 8, 15, 8, 0],
  ],
  'O': <List<double>>[
    <double>[4.5, 0.5, 2, 2.5, 1, 5, 1, 10, 2, 12.5, 4.5, 14.5, 6.5, 12.5, 7.5, 10, 7.5, 5, 6.5, 2.5, 4.5, 0.5],
  ],
  'P': <List<double>>[
    <double>[1, 15, 1, 0, 5.5, 0, 7.5, 2, 7.5, 6, 5.5, 8, 1, 8],
  ],
  'Q': <List<double>>[
    <double>[4.5, 0.5, 2, 2.5, 1, 5, 1, 10, 2, 12.5, 4.5, 14.5, 6.5, 12.5, 7.5, 10, 7.5, 5, 6.5, 2.5, 4.5, 0.5],
    <double>[5.5, 11, 8.5, 15],
  ],
  'R': <List<double>>[
    <double>[1, 15, 1, 0, 5.5, 0, 7.5, 2, 7.5, 6, 5.5, 8, 1, 8],
    <double>[4, 8, 8, 15],
  ],
  'S': <List<double>>[
    <double>[8, 2, 6, 0.5, 3, 0.5, 1, 2.5, 1, 6, 3, 7.5, 6, 7.5, 8, 9.5, 8, 13, 6, 14.5, 3, 14.5, 1, 13],
  ],
  'T': <List<double>>[
    <double>[1, 0, 8, 0],
    <double>[4.5, 0, 4.5, 15],
  ],
  'U': <List<double>>[
    <double>[1, 0, 1, 12, 3, 14.5, 6, 14.5, 8, 12, 8, 0],
  ],
  'V': <List<double>>[
    <double>[1, 0, 4.5, 15, 8, 0],
  ],
  'W': <List<double>>[
    <double>[0.5, 0, 3, 15, 5, 6, 7, 15, 9.5, 0],
  ],
  'X': <List<double>>[
    <double>[1, 0, 8, 15],
    <double>[8, 0, 1, 15],
  ],
  'Y': <List<double>>[
    <double>[1, 0, 4.5, 7.5, 8, 0],
    <double>[4.5, 7.5, 4.5, 15],
  ],
  'Z': <List<double>>[
    <double>[1, 0, 8, 0, 1, 15, 8, 15],
  ],
  '0': <List<double>>[
    <double>[4.5, 0.5, 2, 2.5, 1, 5, 1, 10, 2, 12.5, 4.5, 14.5, 6.5, 12.5, 7.5, 10, 7.5, 5, 6.5, 2.5, 4.5, 0.5],
  ],
  '1': <List<double>>[
    <double>[2, 2.5, 4.5, 0.5, 4.5, 15],
  ],
  '2': <List<double>>[
    <double>[1.5, 3, 3.5, 0.5, 6.5, 0.5, 8, 2.5, 8, 5, 1, 15, 8, 15],
  ],
  '3': <List<double>>[
    <double>[1.5, 2, 4, 0.5, 7, 2, 7, 6, 4, 7.5],
    <double>[4, 7.5, 7, 9, 7, 13, 4, 14.5, 1.5, 13],
  ],
  '4': <List<double>>[
    <double>[6, 0, 6, 15],
    <double>[6, 0, 1, 10, 8, 10],
  ],
  '5': <List<double>>[
    <double>[8, 0, 2, 0, 2, 6, 6, 6, 8, 8.5, 8, 12, 6, 14.5, 2, 14],
  ],
  '6': <List<double>>[
    <double>[7, 1, 4, 0.5, 1.5, 3, 1, 6, 1, 11, 2.5, 14, 5.5, 14, 7.5, 12, 7.5, 9.5, 5.5, 7.5, 2.5, 7.5, 1, 9.5],
  ],
  '7': <List<double>>[
    <double>[1, 0, 8, 0, 3.5, 15],
  ],
  '8': <List<double>>[
    <double>[4.5, 0.5, 2.5, 2, 2.5, 5.5, 4.5, 7.5, 6.5, 5.5, 6.5, 2, 4.5, 0.5],
    <double>[4.5, 7.5, 1.5, 9.5, 1.5, 12.5, 4.5, 14.5, 7.5, 12.5, 7.5, 9.5, 4.5, 7.5],
  ],
  '9': <List<double>>[
    <double>[2, 14, 4.5, 14.5, 7, 12, 7.5, 9, 7.5, 4, 6, 1, 3, 0.5, 1, 2.5, 1, 5, 3, 7, 6, 7, 7.5, 5],
  ],
  '.': <List<double>>[
    <double>[4, 13.5, 4, 15],
  ],
  ',': <List<double>>[
    <double>[4.5, 13, 3.5, 15.5],
  ],
  '-': <List<double>>[
    <double>[1.5, 7.5, 6.5, 7.5],
  ],
  '!': <List<double>>[
    <double>[4, 0, 4, 10],
    <double>[4, 13, 4, 15],
  ],
  '?': <List<double>>[
    <double>[1.5, 3, 3.5, 0.5, 6, 0.5, 7.5, 2.5, 7.5, 5, 4.5, 7, 4.5, 10],
    <double>[4.5, 13, 4.5, 15],
  ],
  "'": <List<double>>[
    <double>[4, 0, 4, 3],
  ],
  '"': <List<double>>[
    <double>[3.5, 0, 3.5, 3],
    <double>[5.5, 0, 5.5, 3],
  ],
  ':': <List<double>>[
    <double>[4, 5, 4, 7],
    <double>[4, 11, 4, 13],
  ],
  ';': <List<double>>[
    <double>[4, 5, 4, 7],
    <double>[4.5, 11, 3.5, 13.5],
  ],
  '(': <List<double>>[
    <double>[6, 0, 3.5, 4, 3.5, 11, 6, 15],
  ],
  ')': <List<double>>[
    <double>[3, 0, 5.5, 4, 5.5, 11, 3, 15],
  ],
  '/': <List<double>>[
    <double>[8, 0, 1, 15],
  ],
  '+': <List<double>>[
    <double>[4.5, 3, 4.5, 12],
    <double>[0.5, 7.5, 8.5, 7.5],
  ],
  '=': <List<double>>[
    <double>[1, 6, 7, 6],
    <double>[1, 9, 7, 9],
  ],
};

/// Width of [text] in font units at 1× scale (advance widths plus gaps).
double measureUnits(String text) {
  var width = 0.0;
  for (final char in text.toUpperCase().split('')) {
    final glyph = _glyphs[char];
    if (glyph == null || glyph.isEmpty) {
      width += _spaceAdvance;
      continue;
    }
    var max = 0.0;
    for (final stroke in glyph) {
      for (var i = 0; i + 1 < stroke.length; i += 2) {
        if (stroke[i] > max) max = stroke[i];
      }
    }
    width += max;
  }
  // Gaps sit between characters only; add back the trailing gap for n chars.
  if (text.isEmpty) return 0;
  return width + _gap * (text.length - 1);
}

bool _isUpper(String c) {
  if (c.isEmpty) return false;
  final r = c.codeUnitAt(0);
  return r >= 65 && r <= 90; // A-Z
}

bool _isLowerOrDigit(String c) {
  if (c.isEmpty) return false;
  final r = c.codeUnitAt(0);
  return (r >= 97 && r <= 122) || (r >= 48 && r <= 57); // a-z, 0-9
}

/// Inserts spaces at camelCase word boundaries so merged OCR output reads as
/// separate words when drawn (e.g. `HiHowAreyou` -> `Hi How Areyou`). It
/// breaks before a capital that follows a lowercase letter or digit, and keeps
/// an acronym attached to its trailing word (`XMLParser` -> `XML Parser`).
/// Existing spaces are preserved and no leading/trailing space is added.
String insertWordSpaces(String text) {
  final chars = text.split('');
  final out = StringBuffer();
  for (var i = 0; i < chars.length; i++) {
    final c = chars[i];
    if (i > 0) {
      final p = chars[i - 1];
      final next = i + 1 < chars.length ? chars[i + 1] : '';
      final lowerToUpper = _isLowerOrDigit(p) && _isUpper(c);
      final acronymBoundary = _isUpper(p) && _isUpper(c) && _isLowerOrDigit(next);
      if (lowerToUpper || acronymBoundary) out.write(' ');
    }
    out.write(c);
  }
  return out.toString();
}

/// Cubic Catmull-Rom interpolation between [p1] and [p2] at [t].
Offset _catmull(Offset p0, Offset p1, Offset p2, Offset p3, double t) {
  final t2 = t * t;
  final t3 = t2 * t;
  double axis(double a0, double a1, double a2, double a3) => 0.5 *
      ((2 * a1) +
          (-a0 + a2) * t +
          (2 * a0 - 5 * a1 + 4 * a2 - a3) * t2 +
          (-a0 + 3 * a1 - 3 * a2 + a3) * t3);
  return Offset(axis(p0.dx, p1.dx, p2.dx, p3.dx),
      axis(p0.dy, p1.dy, p2.dy, p3.dy));
}

/// Resamples a polyline into a smooth curve with roughly [spacing]-px steps.
/// Straight 2-point segments are densified too, so their interior points can
/// still carry a thick downstroke (otherwise a lone bar would taper thin at
/// both ends and read as a hairline).
List<Offset> _smooth(List<Offset> pts, double spacing) {
  if (pts.length < 2) return pts;
  if (pts.length == 2) {
    final steps = ((pts[1] - pts[0]).distance / spacing).clamp(2, 24).round();
    return <Offset>[
      for (var s = 0; s <= steps; s++) Offset.lerp(pts[0], pts[1], s / steps)!,
    ];
  }
  final out = <Offset>[];
  for (var i = 0; i < pts.length - 1; i++) {
    final p0 = pts[i == 0 ? 0 : i - 1];
    final p1 = pts[i];
    final p2 = pts[i + 1];
    final p3 = pts[i + 2 >= pts.length ? pts.length - 1 : i + 2];
    final steps = ((p2 - p1).distance / spacing).clamp(2, 24).round();
    for (var s = 0; s < steps; s++) {
      out.add(_catmull(p0, p1, p2, p3, s / steps));
    }
  }
  out.add(pts.last);
  return out;
}

/// Assigns per-point pen pressure to a smoothed stroke: heavier on downward
/// travel, lighter on upward travel, with the ends tapered so the pen lifts.
List<InkPoint> _withPressure(List<Offset> pts) {
  final n = pts.length;
  final out = <InkPoint>[];
  for (var i = 0; i < n; i++) {
    var dir = 0.0; // -1 (up) .. +1 (down)
    if (i > 0) {
      final dx = (pts[i].dx - pts[i - 1].dx).abs();
      final dy = pts[i].dy - pts[i - 1].dy;
      final mag = dx + dy.abs();
      if (mag > 1e-6) dir = (dy / mag).clamp(-1.0, 1.0);
    }
    var p = 0.62 + 0.34 * dir; // ~0.28 upstroke .. ~0.96 downstroke
    final t = n <= 1 ? 1.0 : i / (n - 1);
    final edge = math.min(1.0, math.min(t, 1 - t) / 0.12);
    p = 0.24 + (p - 0.24) * edge; // thin out at the pen lift
    out.add(InkPoint(pts[i], p.clamp(0.15, 1.0)));
  }
  return out;
}

/// Converts [text] into multi-stroke handwriting pen strokes.
///
/// [capHeightPx] sets the capital-letter height in output units; [origin] is
/// the top-left of the first line. A deterministic small [jitter] (seeded by
/// the text itself) wobbles each point for an organic feel, and [slant] leans
/// the letters rightward. Returns one point list per pen-down movement (a new
/// list = a pen lift); each point carries its own pen pressure. Text is
/// single-line (newlines are treated as spaces).
List<List<InkPoint>> textToStrokes(
  String text, {
  required double capHeightPx,
  Offset origin = Offset.zero,
  double jitter = 0.06,
  double slant = 0.08,
}) {
  if (text.trim().isEmpty) return <List<InkPoint>>[];
  final scale = capHeightPx / _capHeight;
  // Deterministic pseudo-random wobble so results are reproducible.
  var seed = 0;
  for (final unit in text.codeUnits) {
    seed = (seed * 31 + unit) & 0x7fffffff;
  }
  final rng = math.Random(seed);
  double wobble() => (rng.nextDouble() * 2 - 1) * jitter * capHeightPx / _capHeight;
  final spacing = (capHeightPx * 0.09).clamp(1.5, 6.0);

  final strokes = <List<InkPoint>>[];
  var x = 0.0;
  for (final char in text.toUpperCase().split('')) {
    final glyph = _glyphs[char];
    if (glyph == null || glyph.isEmpty) {
      x += _spaceAdvance + _gap;
      continue;
    }
    var maxDx = 0.0;
    for (final flat in glyph) {
      // Font units -> px, with a rightward slant (top leans right) and jitter.
      final raw = <Offset>[];
      for (var i = 0; i + 1 < flat.length; i += 2) {
        final px = flat[i];
        final py = flat[i + 1];
        if (px > maxDx) maxDx = px;
        final sx = px + slant * (_capHeight - py);
        raw.add(Offset(
          origin.dx + (x + sx) * scale + wobble(),
          origin.dy + py * scale + wobble(),
        ));
      }
      strokes.add(_withPressure(_smooth(raw, spacing)));
    }
    x += maxDx + _gap;
  }
  return strokes;
}
