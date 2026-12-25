import 'dart:io' show Directory;
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:inkfinity_flutter/storage/notebook_store.dart';

void main() {
  late Directory temp;
  late NotebookStore store;

  setUp(() async {
    temp = await Directory.systemTemp.createTemp('inkfinity_store_test');
    // NotebookStore's constructor takes the root directly, so no path_provider
    // platform channel is needed here (only the static open() uses it).
    store = NotebookStore(temp);
  });

  tearDown(() async {
    if (temp.existsSync()) await temp.delete(recursive: true);
  });

  test('a created notebook lists with its title', () async {
    final id = await store.create('Alpha');
    final summaries = await store.list();
    expect(summaries, hasLength(1));
    expect(summaries.single.id, id);
    expect(summaries.single.title, 'Alpha');
    expect(summaries.single.pageCount, 0);
  });

  test('pages round-trip through save/load in order', () async {
    final id = await store.create('Note');
    final pages = <Uint8List>[
      Uint8List.fromList(<int>[10, 20, 30]),
      Uint8List.fromList(<int>[40, 50]),
      Uint8List.fromList(<int>[60, 70, 80, 90]),
    ];
    await store.save(id, title: 'Note', pages: pages);

    final reloaded = await store.loadPages(id);
    expect(reloaded, hasLength(3));
    for (var i = 0; i < pages.length; i++) {
      expect(reloaded[i], pages[i]);
    }
    expect((await store.list()).single.pageCount, 3);
  });

  test('saving fewer pages prunes the stale files', () async {
    final id = await store.create('Trim');
    await store.save(id, title: 'Trim', pages: <Uint8List>[
      Uint8List.fromList(<int>[1]),
      Uint8List.fromList(<int>[2]),
      Uint8List.fromList(<int>[3]),
    ]);
    await store.save(id, title: 'Trim', pages: <Uint8List>[
      Uint8List.fromList(<int>[9]),
    ]);
    final reloaded = await store.loadPages(id);
    expect(reloaded, hasLength(1));
    expect(reloaded.single, <int>[9]);
  });

  test('rename updates the title', () async {
    final id = await store.create('Old');
    await store.rename(id, 'New');
    expect(await store.titleOf(id), 'New');
  });

  test('delete removes the notebook directory', () async {
    final id = await store.create('Gone');
    await store.delete(id);
    expect(await store.list(), isEmpty);
  });

  test('newUuid yields a v4-shaped identifier', () {
    final uuid = newUuid();
    expect(
      RegExp(r'^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$')
          .hasMatch(uuid),
      isTrue,
    );
  });
}
