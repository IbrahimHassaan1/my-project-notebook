import 'package:flutter_test/flutter_test.dart';
import 'package:inkfinity_flutter/canvas/hershey_font.dart';

void main() {
  test('multi-stroke letters lift the pen', () {
    // These letters need disconnected strokes; a single polyline = the old bug.
    expect(textToStrokes('H', capHeightPx: 30).length, 3, reason: 'H = 2 verticals + bar');
    expect(textToStrokes('T', capHeightPx: 30).length, 2, reason: 'T = bar + stem');
    expect(textToStrokes('K', capHeightPx: 30).length, 3, reason: 'K = spine + arm + leg');
    expect(textToStrokes('X', capHeightPx: 30).length, 2, reason: 'X = two diagonals');
    expect(textToStrokes('Y', capHeightPx: 30).length, 2, reason: 'Y = arms + stem');
    expect(textToStrokes('4', capHeightPx: 30).length, 2, reason: '4 = stem + angle');
  });

  test('strokes carry variable pressure within the pen range', () {
    final strokes = textToStrokes('H', capHeightPx: 30);
    var min = 2.0;
    var max = -1.0;
    for (final s in strokes) {
      for (final p in s) {
        if (p.pressure < min) min = p.pressure;
        if (p.pressure > max) max = p.pressure;
      }
    }
    expect(min, greaterThanOrEqualTo(0.15));
    expect(max, lessThanOrEqualTo(1.0));
    // Downstrokes should be heavier than the lifted ends.
    expect(max - min, greaterThan(0.3));
  });

  test('every glyph stays inside the font box (slanted, smoothed)', () {
    const sample = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789';
    // jitter=0 so we test pure geometry; capHeightPx=15 => 1 unit == 1 px.
    // Slant leans the tops right and Catmull-Rom bows corners, so the box is
    // a touch wider than the raw stick font.
    for (final ch in sample.split('')) {
      final strokes = textToStrokes(ch, capHeightPx: 15, jitter: 0);
      expect(strokes, isNotEmpty, reason: '$ch produced no strokes');
      for (final s in strokes) {
        for (final p in s) {
          expect(p.pos.dx, inInclusiveRange(-2.0, 13.0), reason: '$ch x out of range');
          expect(p.pos.dy, inInclusiveRange(-2.0, 18.0), reason: '$ch y out of range');
        }
      }
    }
  });

  test('a word lays out left-to-right with increasing advance', () {
    final strokes = textToStrokes('HOW', capHeightPx: 30, jitter: 0);
    var maxX = 0.0;
    for (final s in strokes) {
      for (final p in s) {
        if (p.pos.dx > maxX) maxX = p.pos.dx;
      }
    }
    // 3 letters ~ (8+3)*2 + 8 wide, scaled by 30/15=2 => well past 40px.
    expect(maxX, greaterThan(40));
    expect(measureUnits('HOW'), greaterThan(20));
  });

  test('insertWordSpaces splits merged OCR words at capitals', () {
    expect(insertWordSpaces('HiHowAreyou'), 'Hi How Areyou');
    expect(insertWordSpaces('XMLParser'), 'XML Parser');
    expect(insertWordSpaces('Hello World'), 'Hello World'); // keeps existing spaces
    expect(insertWordSpaces('ABC'), 'ABC'); // trailing acronym stays whole
    expect(insertWordSpaces(''), '');
  });
}
