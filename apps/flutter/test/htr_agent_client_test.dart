import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:inkfinity_flutter/services/htr_agent_client.dart';

/// Deterministic stand-in for the network: captures the outgoing request and
/// replays a canned streamed response, so we exercise [HttpHtrAgentClient]
/// (path/query, multipart body, JSON parsing, error mapping) with no sockets.
class _StubClient extends http.BaseClient {
  _StubClient(this.onSend);

  final Future<http.StreamedResponse> Function(http.BaseRequest request) onSend;

  @override
  Future<http.StreamedResponse> send(http.BaseRequest request) => onSend(request);

  static http.StreamedResponse json(Object body, int status) {
    final bytes = utf8.encode(jsonEncode(body));
    return http.StreamedResponse(
      Stream<Uint8List>.value(Uint8List.fromList(bytes)),
      status,
      headers: <String, String>{'content-type': 'application/json'},
    );
  }
}

void main() {
  group('HttpHtrAgentClient', () {
    test('POSTs multipart to /v1/agent, carries task, parses the result', () async {
      late http.BaseRequest captured;
      final client = HttpHtrAgentClient(
        base: Uri.parse('http://127.0.0.1:8000/'),
        client: _StubClient((request) async {
          captured = request;
          return _StubClient.json(<String, Object>{
            'raw': 'helo wrold',
            'corrected': 'hello world',
            'summary': 'A greeting.',
            'keywords': <String>['hello', 'world'],
          }, 200);
        }),
      );

      final result = await client.recognizeAndSummarize(
        Uint8List.fromList(<int>[1, 2, 3, 4]),
        task: 'keywords',
      );

      expect(captured.method, 'POST');
      expect(captured.url.path, '/v1/agent');
      expect(captured.url.queryParameters['task'], 'keywords');
      expect(captured, isA<http.MultipartRequest>());
      final files = (captured as http.MultipartRequest).files;
      expect(files, hasLength(1));
      expect(files.single.field, 'image');
      expect(files.single.filename, 'page.png');

      expect(result.raw, 'helo wrold');
      expect(result.corrected, 'hello world');
      expect(result.summary, 'A greeting.');
      expect(result.keywords, <String>['hello', 'world']);
    });

    test('maps a non-200 response to AgentException with the server detail', () async {
      final client = HttpHtrAgentClient(
        base: Uri.parse('http://host:8000'),
        client: _StubClient(
          (_) async => _StubClient.json(<String, Object>{'detail': 'bad image'}, 415),
        ),
      );

      await expectLater(
        client.recognizeAndSummarize(Uint8List(0)),
        throwsA(
          isA<AgentException>()
              .having((AgentException e) => e.statusCode, 'statusCode', 415)
              .having((AgentException e) => e.message, 'message', 'bad image'),
        ),
      );
    });

    test('health() is true only for a 200', () async {
      final ok = HttpHtrAgentClient(
        base: Uri.parse('http://h:8000'),
        client: _StubClient((_) async => _StubClient.json(<String, Object>{'status': 'ok'}, 200)),
      );
      final bad = HttpHtrAgentClient(
        base: Uri.parse('http://h:8000'),
        client: _StubClient((_) async => _StubClient.json(<String, Object>{}, 500)),
      );
      expect(await ok.health(), isTrue);
      expect(await bad.health(), isFalse);
    });

    test('health() returns false when the request throws', () async {
      final client = HttpHtrAgentClient(
        base: Uri.parse('http://h:8000'),
        client: _StubClient((_) async => throw http.ClientException('refused')),
      );
      expect(await client.health(), isFalse);
    });
  });

  group('AgentResult.fromJson', () {
    test('tolerates missing fields', () {
      final result = AgentResult.fromJson(<String, dynamic>{});
      expect(result.raw, isEmpty);
      expect(result.keywords, isEmpty);
    });
  });

  group('FakeHtrAgentClient', () {
    test('records the call and returns a canned result', () async {
      final fake = FakeHtrAgentClient();
      final result = await fake.recognizeAndSummarize(
        Uint8List.fromList(<int>[9]),
        task: 'rephrase',
      );
      expect(fake.calls, 1);
      expect(fake.lastTask, 'rephrase');
      expect(result.corrected, 'hello world');
    });

    test('throws when configured to simulate an outage', () async {
      final fake = FakeHtrAgentClient(throwOnCall: true);
      await expectLater(
        fake.recognizeAndSummarize(Uint8List(0)),
        throwsA(isA<AgentException>()),
      );
    });
  });
}
