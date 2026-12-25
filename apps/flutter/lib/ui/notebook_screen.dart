import 'dart:io' show File;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart' show RenderRepaintBoundary;
import 'package:path_provider/path_provider.dart';
import 'package:shared_preferences/shared_preferences.dart';

import '../bridge/ffi_engine.dart';
import '../canvas/hershey_font.dart';
import '../canvas/ink_canvas.dart';
import '../model/paper.dart';
import '../services/htr_agent_client.dart';
import '../state/notebook_controller.dart';
import '../storage/notebook_store.dart';

/// The drawing surface for one notebook: engine session, tool strip, pen and
/// paper panels, layers drawer, page manager and save/export. Mirrors the web
/// demo's control set, expressed with Material widgets instead of CSS.
class NotebookScreen extends StatefulWidget {
  const NotebookScreen({
    required this.store,
    required this.notebookId,
    required this.title,
    super.key,
  });

  final NotebookStore store;
  final String notebookId;
  final String title;

  @override
  State<NotebookScreen> createState() => _NotebookScreenState();
}

class _NotebookScreenState extends State<NotebookScreen> {
  late final NotebookController _controller;
  String _title = '';
  bool _busy = false;

  static const _paperKey = 'inkfinity.paper';
  static const _sheetKey = 'inkfinity.sheet';
  static const _agentUrlKey = 'inkfinity.agentUrl';
  static const _defaultAgentUrl = 'http://127.0.0.1:8000';

  final GlobalKey _canvasKey = GlobalKey();
  String _agentUrl = _defaultAgentUrl;
  HtrAgentClient _agent = HttpHtrAgentClient(base: Uri.parse(_defaultAgentUrl));

  @override
  void initState() {
    super.initState();
    _title = widget.title;
    _controller = NotebookController(
      engine: FfiInkEngine(),
      surfaceWidth: 1000,
      surfaceHeight: 700,
    );
    _restorePaper();
    _restoreAgentUrl();
    _loadNotebook();
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  Future<void> _loadNotebook() async {
    final pages = await widget.store.loadPages(widget.notebookId);
    if (!mounted) return;
    if (pages.isNotEmpty) {
      _controller.openPages(pages);
    }
    setState(() {});
  }

  Future<void> _restorePaper() async {
    final prefs = await SharedPreferences.getInstance();
    if (!mounted) return;
    setState(() {
      _controller.sheetIndex = (prefs.getInt(_sheetKey) ?? 0).clamp(0, kSheets.length - 1);
      final rulingIndex = prefs.getInt(_paperKey) ?? Ruling.ruled.index;
      if (rulingIndex >= 0 && rulingIndex < Ruling.values.length) {
        _controller.ruling = Ruling.values[rulingIndex];
      }
    });
  }

  Future<void> _persistPaper() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.setInt(_paperKey, _controller.ruling.index);
    await prefs.setInt(_sheetKey, _controller.sheetIndex);
  }

  Future<void> _save() async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      final pages = _controller.exportAllPages();
      await widget.store.save(widget.notebookId, title: _title, pages: pages);
      _toast('${pages.length} page(s) saved.');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _exportPdf() async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      final bytes = _controller.exportPdf();
      if (bytes.isEmpty) {
        _toast('Nothing to export.');
        return;
      }
      final documents = await getApplicationDocumentsDirectory();
      final safe = _title.replaceAll(RegExp(r'[^\w\-]+'), '_');
      final path = '${documents.path}/$safe.pdf';
      await File(path).writeAsBytes(bytes);
      _toast('PDF written to $path');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  /// Removes every whitespace run from a URL. Soft keyboards on some tablets
  /// insert a visible space before ':' which would otherwise poison Uri.parse.
  static String _sanitizeAgentUrl(String raw) =>
      raw.replaceAll(RegExp(r'\s+'), '');

  Future<void> _restoreAgentUrl() async {
    final prefs = await SharedPreferences.getInstance();
    final url = _sanitizeAgentUrl(prefs.getString(_agentUrlKey) ?? '');
    if (url.isEmpty || !mounted) return;
    setState(() {
      _agentUrl = url;
      _agent = HttpHtrAgentClient(base: Uri.parse(url));
    });
  }

  /// Rasterizes the current page (paper ruling + ink) to PNG bytes via the
  /// canvas [RepaintBoundary]. Pixel ratio 2 keeps strokes crisp for HTR.
  Future<Uint8List> _captureCanvasPng() async {
    final boundary = _canvasKey.currentContext?.findRenderObject() as RenderRepaintBoundary?;
    if (boundary == null) throw StateError('canvas is not ready');
    final image = await boundary.toImage(pixelRatio: 2);
    final byteData = await image.toByteData(format: ui.ImageByteFormat.png);
    image.dispose();
    if (byteData == null) throw StateError('failed to encode page');
    return byteData.buffer.asUint8List();
  }

  Future<void> _correctAndSummarize() async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      final png = await _captureCanvasPng();
      final result = await _agent.recognizeAndSummarize(png);
      if (!mounted) return;
      // Handwriting is a bonus on top of the results sheet: never let a
      // rendering hiccup swallow the recognized/corrected text.
      try {
        _writeHandwriting(result);
      } catch (_) {
        // Ignore; the sheet below still reports the recognition outcome.
      }
      await _showAgentSheet(result);
    } on AgentException catch (e) {
      _toast('Agent error: ${e.message}');
    } on Exception catch (e) {
      _toast('Could not reach the agent at $_agentUrl ($e)');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _configureAgentUrl() async {
    final controller = TextEditingController(text: _agentUrl);
    final next = await showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Agent URL'),
        content: TextField(
          controller: controller,
          autofocus: true,
          keyboardType: TextInputType.url,
          decoration: const InputDecoration(hintText: 'http://192.168.0.10:8000'),
        ),
        actions: <Widget>[
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          FilledButton(
            onPressed: () => Navigator.pop(context, controller.text),
            child: const Text('Save'),
          ),
        ],
      ),
    );
    if (next == null) return;
    final url = _sanitizeAgentUrl(next);
    if (url.isEmpty) return;
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_agentUrlKey, url);
    if (!mounted) return;
    setState(() {
      _agentUrl = url;
      _agent = HttpHtrAgentClient(base: Uri.parse(url));
    });
    _toast('Agent URL saved: $url');
  }

  /// Re-writes the recognized text on the canvas as one tidy, left-aligned
  /// column sitting below all of the original ink. Each grounding box is
  /// normalized to [0, 1000] over the captured viewport, so boxes map straight
  /// back to the screen-space staging the engine consumes. Lines are ordered
  /// top-to-bottom, snapped to a shared left margin, and given a uniform cap
  /// height and even baseline spacing, so the rewrite reads as organized notes
  /// rather than echoes scattered at each original position.
  void _writeHandwriting(AgentResult result) {
    if (result.lines.isEmpty) return;
    final renderObject = _canvasKey.currentContext?.findRenderObject();
    if (renderObject is! RenderBox || !renderObject.hasSize) return;
    const pad = 16.0;
    final size = renderObject.size;

    // Gather the grounded, non-empty lines and the extent of the original ink.
    final entries = <({Rect rect, String text})>[];
    var bottom = 0.0;
    var left = size.width;
    var heightSum = 0.0;
    for (final line in result.lines) {
      final box = line.box;
      if (box == null || box.length < 4 || line.text.trim().isEmpty) continue;
      final rect = Rect.fromLTRB(
        size.width * box[0] / 1000,
        size.height * box[1] / 1000,
        size.width * box[2] / 1000,
        size.height * box[3] / 1000,
      );
      if (rect.width <= 0 || rect.height <= 0) continue;
      // Split merged OCR words ("HiHowAreyou") at capital boundaries so the
      // rewrite reads as separate handwritten words.
      entries.add((rect: rect, text: insertWordSpaces(line.text)));
      if (rect.bottom > bottom) bottom = rect.bottom;
      if (rect.left < left) left = rect.left;
      heightSum += rect.height;
    }
    if (entries.isEmpty) return;
    // Reading order: organize scattered lines top-to-bottom.
    entries.sort((a, b) => a.rect.top.compareTo(b.rect.top));

    // Shared left margin (where the writing begins) and a cap height sized off
    // the average source line so the column reads as the same hand.
    final marginX = left.clamp(pad, size.width * 0.5);
    var capHeight = ((heightSum / entries.length) * 0.6).clamp(16.0, 120.0);

    // Fit the widest line inside the viewport width, never below legibility.
    var widestUnits = 0.0;
    for (final e in entries) {
      final u = measureUnits(e.text);
      if (u > widestUnits) widestUnits = u;
    }
    final availW = size.width - marginX - pad;
    if (widestUnits > 0 && availW > 0) {
      final maxByWidth = availW * 15.0 / widestUnits;
      if (maxByWidth < capHeight) {
        capHeight = maxByWidth < 14.0 ? 14.0 : maxByWidth;
      }
    }

    // Even baseline spacing, tightened (but not below a legible line height)
    // so the whole block still lands on screen beneath the original ink.
    final startY = bottom + capHeight * 0.8;
    var lineSpacing = capHeight * 1.9;
    if (entries.length > 1) {
      final maxSpacing = (size.height - startY - pad) / (entries.length - 1);
      final floor = capHeight * 1.2;
      if (maxSpacing < lineSpacing) lineSpacing = maxSpacing < floor ? floor : maxSpacing;
    }

    final strokes = <List<InkPoint>>[];
    for (var i = 0; i < entries.length; i++) {
      final origin = Offset(marginX, startY + i * lineSpacing);
      strokes.addAll(
        textToStrokes(entries[i].text, capHeightPx: capHeight, origin: origin),
      );
    }
    if (strokes.isEmpty) return;
    // Inked weight scaled to the letter size so variable pressure reads as
    // handwriting rather than a hairline.
    _controller.addInkStrokes(
      strokes,
      widthPx: (capHeight * 0.10).clamp(2.0, 9.0),
    );
    _toast('Wrote recognized text in handwriting');
  }

  Future<void> _showAgentSheet(AgentResult result) {
    return showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (context) => SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(20, 20, 20, 12),
          child: SingleChildScrollView(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                const Text('Recognized', style: TextStyle(fontWeight: FontWeight.bold)),
                SelectableText(result.raw.isEmpty ? '(nothing recognized)' : result.raw),
                const SizedBox(height: 14),
                const Text('Corrected', style: TextStyle(fontWeight: FontWeight.bold)),
                SelectableText(result.corrected.isEmpty ? '(none)' : result.corrected),
                const SizedBox(height: 14),
                const Text('Summary', style: TextStyle(fontWeight: FontWeight.bold)),
                SelectableText(result.summary.isEmpty ? '(no summary)' : result.summary),
                if (result.keywords.isNotEmpty) ...<Widget>[
                  const SizedBox(height: 14),
                  const Text('Keywords', style: TextStyle(fontWeight: FontWeight.bold)),
                  const SizedBox(height: 6),
                  Wrap(
                    spacing: 6,
                    runSpacing: 6,
                    children: <Widget>[
                      for (final keyword in result.keywords)
                        Chip(label: Text(keyword)),
                    ],
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }

  void _toast(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(message)));
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: GestureDetector(
          onDoubleTap: _renameNotebook,
          child: Text(_title, overflow: TextOverflow.ellipsis),
        ),
        actions: <Widget>[
          AnimatedBuilder(
            animation: _controller,
            builder: (context, _) => IconButton(
              icon: const Icon(Icons.undo),
              onPressed: _controller.canUndo ? _controller.undo : null,
            ),
          ),
          AnimatedBuilder(
            animation: _controller,
            builder: (context, _) => IconButton(
              icon: const Icon(Icons.redo),
              onPressed: _controller.canRedo ? _controller.redo : null,
            ),
          ),
          IconButton(
            tooltip: 'Correct & summarize',
            onPressed: _busy ? null : _correctAndSummarize,
            icon: const Icon(Icons.spellcheck),
          ),
          IconButton(onPressed: _save, icon: const Icon(Icons.save)),
          PopupMenuButton<String>(
            onSelected: (value) => switch (value) {
              'paper' => _openPaperPicker(),
              'layers' => _openLayers(),
              'pages' => _openPageManager(),
              'pdf' => _exportPdf(),
              'agent' => _configureAgentUrl(),
              'reset' => _controller.resetView(),
              _ => null,
            },
            itemBuilder: (context) => const <PopupMenuEntry<String>>[
              PopupMenuItem<String>(value: 'paper', child: Text('Paper')),
              PopupMenuItem<String>(value: 'layers', child: Text('Layers')),
              PopupMenuItem<String>(value: 'pages', child: Text('Pages')),
              PopupMenuItem<String>(value: 'pdf', child: Text('Export PDF')),
              PopupMenuItem<String>(value: 'agent', child: Text('Agent URL')),
              PopupMenuItem<String>(value: 'reset', child: Text('Reset view')),
            ],
          ),
        ],
      ),
      body: Column(
        children: <Widget>[
          Expanded(child: InkCanvas(controller: _controller, captureKey: _canvasKey)),
          _buildPageChip(),
          _bottomStrip(),
        ],
      ),
    );
  }

  Widget _buildPageChip() {
    return AnimatedBuilder(
      animation: _controller,
      builder: (context, _) {
        return Padding(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
          child: Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: <Widget>[
              ActionChip(
                avatar: const Icon(Icons.tune, size: 18),
                label: Text(_toolLabel(_controller.tool)),
                onPressed: _openPenSettings,
              ),
              ActionChip(
                avatar: const Icon(Icons.description, size: 18),
                label: Text('Page ${_controller.activePage + 1} / ${_controller.pageCount}'),
                onPressed: _openPageManager,
              ),
            ],
          ),
        );
      },
    );
  }

  static String _toolLabel(InkTool tool) => switch (tool) {
        InkTool.pen => 'Pen settings',
        InkTool.eraser => 'Eraser size',
        InkTool.fill => 'Fill style',
        InkTool.hand => 'Pan / pinch',
      };

  Widget _bottomStrip() {
    return AnimatedBuilder(
      animation: _controller,
      builder: (context, _) {
        return NavigationBar(
          height: 64,
          selectedIndex: _controller.tool.index,
          onDestinationSelected: (index) => _controller.setTool(InkTool.values[index]),
          destinations: <Widget>[
            _destination(Icons.draw, 'Pen'),
            _destination(Icons.auto_fix_high, 'Eraser'),
            _destination(Icons.format_color_fill, 'Fill'),
            _destination(Icons.pan_tool, 'Hand'),
          ],
        );
      },
    );
  }

  static NavigationDestination _destination(IconData icon, String label) =>
      NavigationDestination(icon: Icon(icon), label: label);


  Future<void> _renameNotebook() async {
    final controller = TextEditingController(text: _title);
    final next = await showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Rename notebook'),
        content: TextField(controller: controller, autofocus: true),
        actions: <Widget>[
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          FilledButton(
            onPressed: () => Navigator.pop(context, controller.text),
            child: const Text('OK'),
          ),
        ],
      ),
    );
    controller.dispose();
    if (next == null || next.trim().isEmpty || !mounted) return;
    setState(() => _title = next.trim());
    await widget.store.rename(widget.notebookId, _title);
  }

  // ---- pen sheet -----------------------------------------------------------

  void _openPenSettings() {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (context) => _PenSheet(
        controller: _controller,
        onApply: () => _controller.applyPenAndNotify(),
      ),
    );
  }

  // ---- paper picker --------------------------------------------------------

  Future<void> _openPaperPicker() async {
    await showModalBottomSheet<void>(
      context: context,
      builder: (context) => AnimatedBuilder(
        animation: _controller,
        builder: (context, _) {
          return SafeArea(
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text('Sheet', style: Theme.of(context).textTheme.titleMedium),
                  Wrap(
                    spacing: 8,
                    children: <Widget>[
                      for (var index = 0; index < kSheets.length; index++)
                        ChoiceChip(
                          label: Text(kSheets[index].name),
                          selected: _controller.sheetIndex == index,
                          onSelected: (_) {
                            _controller.setPaper(nextSheet: index);
                            _persistPaper();
                          },
                        ),
                    ],
                  ),
                  const SizedBox(height: 16),
                  Text('Ruling', style: Theme.of(context).textTheme.titleMedium),
                  Wrap(
                    spacing: 8,
                    children: <Widget>[
                      for (final ruling in Ruling.values)
                        ChoiceChip(
                          label: Text(ruling.name),
                          selected: _controller.ruling == ruling,
                          onSelected: (_) {
                            _controller.setPaper(nextRuling: ruling);
                            _persistPaper();
                          },
                        ),
                    ],
                  ),
                ],
              ),
            ),
          );
        },
      ),
    );
  }

  // ---- layers drawer -------------------------------------------------------

  Future<void> _openLayers() async {
    await showModalBottomSheet<void>(
      context: context,
      builder: (context) => _LayersSheet(controller: _controller),
    );
  }

  // ---- page manager --------------------------------------------------------

  Future<void> _openPageManager() async {
    await showModalBottomSheet<void>(
      context: context,
      builder: (context) => _PagesSheet(controller: _controller),
    );
  }
}

/// Pen appearance + behaviour controls; mutates [NotebookController] fields and
/// pushes them through `applyPen` on every change so the next stroke reflects
/// them immediately.
class _PenSheet extends StatefulWidget {
  const _PenSheet({required this.controller, required this.onApply});

  final NotebookController controller;
  final VoidCallback onApply;

  @override
  State<_PenSheet> createState() => _PenSheetState();
}

class _PenSheetState extends State<_PenSheet> {
  static const List<List<int>> _palette = <List<int>>[
    <int>[30, 32, 48],
    <int>[210, 40, 45],
    <int>[240, 150, 30],
    <int>[30, 150, 70],
    <int>[40, 110, 220],
    <int>[150, 60, 200],
    <int>[0, 0, 0],
  ];

  @override
  Widget build(BuildContext context) {
    final c = _controller;
    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Text('Color', style: Theme.of(context).textTheme.titleMedium),
              Wrap(
                spacing: 8,
                children: <Widget>[
                  for (final rgb in _palette)
                    GestureDetector(
                      onTap: () => _update(() => c
                        ..penRed = rgb[0]
                        ..penGreen = rgb[1]
                        ..penBlue = rgb[2]),
                      child: Container(
                        width: 36,
                        height: 36,
                        decoration: BoxDecoration(
                          color: Color.fromRGBO(rgb[0], rgb[1], rgb[2], 1),
                          shape: BoxShape.circle,
                          border: Border.all(
                            color: c.penRed == rgb[0] && c.penGreen == rgb[1] && c.penBlue == rgb[2]
                                ? Theme.of(context).colorScheme.primary
                                : Colors.transparent,
                            width: 3,
                          ),
                        ),
                      ),
                    ),
                ],
              ),
              const SizedBox(height: 16),
              _slider('Width', c.penWidth, 0.5, 20, (v) => c.penWidth = v),
              _slider('Opacity', c.penAlpha / 255, 0.1, 1, (v) => c.penAlpha = (v * 255).round()),
              _slider('Eraser radius', c.eraserRadius, 4, 80, (v) => c.eraserRadius = v),
              _slider('Tension', c.tension, 0, 2, (v) => c.tension = v),
              const SizedBox(height: 8),
              Text('Cap', style: Theme.of(context).textTheme.titleMedium),
              SegmentedButton<int>(
                segments: const <ButtonSegment<int>>[
                  ButtonSegment<int>(value: 0, label: Text('Butt')),
                  ButtonSegment<int>(value: 1, label: Text('Round')),
                  ButtonSegment<int>(value: 2, label: Text('Square')),
                ],
                selected: <int>{c.cap},
                onSelectionChanged: (s) => _update(() => c.cap = s.first),
              ),
              const SizedBox(height: 12),
              Text('Fill style', style: Theme.of(context).textTheme.titleMedium),
              SegmentedButton<int>(
                segments: const <ButtonSegment<int>>[
                  ButtonSegment<int>(value: 0, label: Text('Solid')),
                  ButtonSegment<int>(value: 1, label: Text('Diagonal')),
                  ButtonSegment<int>(value: 2, label: Text('Wash')),
                ],
                selected: <int>{c.fillVariant},
                onSelectionChanged: (s) => _update(() => c.fillVariant = s.first),
              ),
              const SizedBox(height: 12),
              Row(
                children: <Widget>[
                  Text('Dashed', style: Theme.of(context).textTheme.titleMedium),
                  Switch(
                    value: c.dashOn > 0,
                    onChanged: (on) => _update(() {
                      c.dashOn = on ? 6 : 0;
                      c.dashOff = on ? 4 : 0;
                    }),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  NotebookController get _controller => widget.controller;

  void _update(void Function() mutate) {
    setState(mutate);
    widget.onApply();
  }

  Widget _slider(String label, double value, double min, double max, ValueChanged<double> onChanged) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Text('$label: ${value.toStringAsFixed(2)}'),
        Slider(value: value.clamp(min, max), min: min, max: max, onChanged: (v) => _update(() => onChanged(v))),
      ],
    );
  }
}

/// Layer manager with the same guards as the web demo (never hide/remove the
/// last layer or the active-only layer).
class _LayersSheet extends StatefulWidget {
  const _LayersSheet({required this.controller});

  final NotebookController controller;

  @override
  State<_LayersSheet> createState() => _LayersSheetState();
}

class _LayersSheetState extends State<_LayersSheet> {
  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: widget.controller,
      builder: (context, _) {
        final c = widget.controller;
        return SafeArea(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Padding(
                padding: const EdgeInsets.all(12),
                child: Row(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: <Widget>[
                    Text('Layers', style: Theme.of(context).textTheme.titleLarge),
                    IconButton(onPressed: () => setState(c.addLayer), icon: const Icon(Icons.add)),
                  ],
                ),
              ),
              Flexible(
                child: ListView.builder(
                  shrinkWrap: true,
                  // Highest z-order reads as the top of the stack.
                  itemCount: c.layerCount,
                  itemBuilder: (context, i) {
                    final index = c.layerCount - 1 - i;
                    final isActive = c.activeLayer == index;
                    final visible = c.layerVisible(index);
                    return ListTile(
                      selected: isActive,
                      selectedTileColor: Theme.of(context).colorScheme.primaryContainer,
                      leading: IconButton(
                        icon: Icon(visible ? Icons.visibility : Icons.visibility_off),
                        onPressed: () => setState(() => c.setLayerVisible(index, !visible)),
                      ),
                      title: Text('Layer ${index + 1}'),
                      trailing: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          IconButton(icon: const Icon(Icons.arrow_upward), onPressed: () => setState(() => c.moveLayer(index, 1))),
                          IconButton(icon: const Icon(Icons.arrow_downward), onPressed: () => setState(() => c.moveLayer(index, -1))),
                          IconButton(icon: const Icon(Icons.delete), onPressed: () => setState(() => c.removeLayer(index))),
                        ],
                      ),
                      onTap: () => setState(() => c.selectLayer(index)),
                    );
                  },
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}

/// Page manager: select, add and remove pages.
class _PagesSheet extends StatefulWidget {
  const _PagesSheet({required this.controller});

  final NotebookController controller;

  @override
  State<_PagesSheet> createState() => _PagesSheetState();
}

class _PagesSheetState extends State<_PagesSheet> {
  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: widget.controller,
      builder: (context, _) {
        final c = widget.controller;
        return SafeArea(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Padding(
                padding: const EdgeInsets.all(12),
                child: Row(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: <Widget>[
                    Text('Pages', style: Theme.of(context).textTheme.titleLarge),
                    IconButton(onPressed: () => setState(c.addPage), icon: const Icon(Icons.add)),
                  ],
                ),
              ),
              Flexible(
                child: ListView.builder(
                  shrinkWrap: true,
                  itemCount: c.pageCount,
                  itemBuilder: (context, index) {
                    final title = c.pageTitle(index);
                    return ListTile(
                      selected: c.activePage == index,
                      leading: CircleAvatar(child: Text('${index + 1}')),
                      title: Text(title.isEmpty ? 'Page ${index + 1}' : title),
                      trailing: c.pageCount > 1
                          ? IconButton(
                              icon: const Icon(Icons.delete_outline),
                              onPressed: () => setState(() => c.removePage(index)),
                            )
                          : null,
                      onTap: () => setState(() => c.selectPage(index)),
                    );
                  },
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}
