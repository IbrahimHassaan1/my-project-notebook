import 'dart:convert';
import 'dart:typed_data';

import 'package:http/http.dart' as http;

/// One recognized line plus its grounding box on the captured page. [box] is
/// `[x1, y1, x2, y2]` per-axis normalized to `[0, 1000]` (the space the
/// Unlimited-OCR backend emits), or null when the backend provided no geometry.
class OcrLine {
  const OcrLine({required this.text, this.box});

  final String text;
  final List<double>? box;

  factory OcrLine.fromJson(Map<String, dynamic> json) {
    final Object? rawBox = json['box'];
    return OcrLine(
      text: (json['text'] ?? '') as String,
      box: rawBox is List
          ? <double>[
              for (final Object? v in rawBox) (v as num).toDouble(),
            ]
          : null,
    );
  }
}

/// Outcome of one agent call: the raw recognized text, the lexicon/spell
/// corrected text, the summary and any keywords the backend returned. Mirrors
/// the `htr_agent` service JSON contract (see the plan).
class AgentResult {
  const AgentResult({
    required this.raw,
    required this.corrected,
    required this.summary,
    required this.keywords,
    this.lines = const <OcrLine>[],
  });

  final String raw;
  final String corrected;
  final String summary;
  final List<String> keywords;

  /// Per-line recognition results with page boxes; only populated by the
  /// full-page Unlimited-OCR backend, empty for other backends.
  final List<OcrLine> lines;

  factory AgentResult.fromJson(Map<String, dynamic> json) => AgentResult(
        raw: (json['raw'] ?? '') as String,
        corrected: (json['corrected'] ?? '') as String,
        summary: (json['summary'] ?? '') as String,
        keywords: <String>[
          for (final Object? e in (json['keywords'] as List? ?? const <Object?>[]))
            e.toString(),
        ],
        lines: <OcrLine>[
          for (final Object? e in (json['lines'] as List? ?? const <Object?>[]))
            if (e is Map<String, dynamic>) OcrLine.fromJson(e),
        ],
      );
}

/// A backend failure, surfaced to the UI with a human-readable reason so the
/// editor can show a graceful "agent offline" message instead of throwing.
class AgentException implements Exception {
  const AgentException(this.message, {this.statusCode});

  final String message;
  final int? statusCode;

  @override
  String toString() => 'AgentException(${statusCode ?? '-'}): $message';
}

/// The contract the editor depends on. Kept abstract so the widget tree is
/// exercised against [FakeHtrAgentClient] with no real network, exactly like
/// the canvas is tested against `FakeEngineApi`.
abstract class HtrAgentClient {
  /// Recognize the ink in [png], correct it, and run [task] (summary/keywords/
  /// rephrase/qa/correct_only) over the result.
  Future<AgentResult> recognizeAndSummarize(Uint8List png, {String task = 'summary'});

  /// Cheap liveness probe so the UI can warn before a full request.
  Future<bool> health();
}

/// Real client: multipart POST to the `htr_agent` FastAPI service.
class HttpHtrAgentClient implements HtrAgentClient {
  HttpHtrAgentClient({required this.base, http.Client? client, Duration? timeout})
      : _client = client ?? http.Client(),
        // Full-page CPU OCR of a tablet viewport measures ~96 s on its own
        // (Unlimited-OCR on llama.cpp), and the Ollama summary rides on top of
        // it, so the round trip can pass 120 s. Give it real headroom.
        _timeout = timeout ?? const Duration(seconds: 180);

  /// Service root, e.g. `http://127.0.0.1:8000` on desktop or the host LAN IP
  /// for the tablet. No trailing slash required.
  final Uri base;
  final http.Client _client;
  final Duration _timeout;

  Uri _endpoint(String path, [Map<String, String>? query]) {
    final root = base.toString();
    final trimmed = root.endsWith('/') ? root.substring(0, root.length - 1) : root;
    final uri = Uri.parse('$trimmed$path');
    return query == null ? uri : uri.replace(queryParameters: query);
  }

  @override
  Future<AgentResult> recognizeAndSummarize(
    Uint8List png, {
    String task = 'summary',
  }) async {
    final request = http.MultipartRequest('POST', _endpoint('/v1/agent', <String, String>{'task': task}))
      ..files.add(
        http.MultipartFile('image', Stream<Uint8List>.value(png).cast<List<int>>(), png.length,
            filename: 'page.png'),
      );
    final streamed = await _client.send(request).timeout(_timeout);
    final response = await http.Response.fromStream(streamed);
    if (response.statusCode != 200) {
      throw AgentException(
        _decodeError(response.body) ?? 'service returned ${response.statusCode}',
        statusCode: response.statusCode,
      );
    }
    final decoded = jsonDecode(response.body) as Map<String, dynamic>;
    return AgentResult.fromJson(decoded);
  }

  @override
  Future<bool> health() async {
    try {
      final response = await _client.get(_endpoint('/healthz')).timeout(const Duration(seconds: 5));
      return response.statusCode == 200;
    } on Exception {
      return false;
    }
  }

  static String? _decodeError(String body) {
    if (body.isEmpty) return null;
    try {
      final json = jsonDecode(body);
      if (json is Map && json['detail'] is String) return json['detail'] as String;
    } on FormatException {
      // Not JSON; fall through to null and let the caller use the status.
    }
    return null;
  }
}

/// Test/offline stand-in that returns canned results and records calls.
class FakeHtrAgentClient implements HtrAgentClient {
  FakeHtrAgentClient({this.result, this.available = true, this.throwOnCall = false});

  AgentResult? result;
  bool available;
  bool throwOnCall;
  int calls = 0;
  Uint8List? lastPng;
  String? lastTask;

  @override
  Future<AgentResult> recognizeAndSummarize(Uint8List png, {String task = 'summary'}) async {
    calls += 1;
    lastPng = png;
    lastTask = task;
    if (throwOnCall) throw const AgentException('service unavailable');
    return result ??
        AgentResult(
          raw: 'helo wrold',
          corrected: 'hello world',
          summary: 'A greeting.',
          keywords: const <String>['hello', 'world'],
        );
  }

  @override
  Future<bool> health() async => available;
}
