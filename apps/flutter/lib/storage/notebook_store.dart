import 'dart:convert' show jsonDecode, jsonEncode, utf8;
import 'dart:io' show Directory, File, FileMode;
import 'dart:math' show Random;
import 'dart:typed_data';

import 'package:path_provider/path_provider.dart';

/// A notebook's directory layout, owned entirely by the shell (the engine only
/// produces/consumes individual `.inkp` page bytes):
///
/// ```text
/// <documents>/notebooks/<uuid>/
///   meta.json           # { id, title, updatedAt }
///   pages/page-0.inkp   # codec pages in draw order
///   pages/page-1.inkp
///   …
/// ```
///
/// Files are written atomically — write `<name>.tmp`, flush, rename over the
/// target — mirroring `ink-storage::store`, so a reader always sees either the
/// previous complete version or the new one. Page payloads are the real INKF
/// `.inkp` encoding, so a notebook stays portable with the web demo.
class NotebookStore {
  NotebookStore(this.rootDir);

  /// The `notebooks` directory that holds one sub-directory per notebook.
  final Directory rootDir;

  /// Opens (creating if needed) the notebooks directory under the app's
  /// documents dir.
  static Future<NotebookStore> open() async {
    final documents = await getApplicationDocumentsDirectory();
    final root = Directory('${documents.path}/notebooks');
    await root.create(recursive: true);
    return NotebookStore(root);
  }

  Directory _dir(String id) => Directory('${rootDir.path}/$id');
  File _metaFile(String id) => File('${_dir(id).path}/meta.json');
  Directory _pagesDir(String id) => Directory('${_dir(id).path}/pages');

  /// Lists every notebook, most-recently-edited first. A directory without a
  /// readable `meta.json` is skipped (it was never fully created).
  Future<List<NotebookSummary>> list() async {
    final summaries = <NotebookSummary>[];
    await for (final entity in rootDir.list()) {
      if (entity is! Directory) continue;
      final id = _basename(entity.path);
      final meta = await _readMeta(id);
      if (meta == null) continue;
      final pages = await _pageFiles(id);
      summaries.add(
        NotebookSummary(
          id: id,
          title: meta['title'] as String? ?? 'Untitled',
          updatedAt: DateTime.tryParse(meta['updatedAt'] as String? ?? '') ??
              entity.statSync().modified,
          pageCount: pages.length,
        ),
      );
    }
    summaries.sort((a, b) => b.updatedAt.compareTo(a.updatedAt));
    return summaries;
  }

  /// Creates an empty notebook and returns its id. No page files are written
  /// yet; the first [save] populates them.
  Future<String> create(String title) async {
    final id = newUuid();
    await _dir(id).create(recursive: true);
    await _pagesDir(id).create(recursive: true);
    await _writeMeta(id, {'id': id, 'title': title, 'updatedAt': DateTime.now().toUtc().toIso8601String()});
    return id;
  }

  /// Rewrites the notebook's page files from [pages] (`.inkp` bytes, in order)
  /// and refreshes its metadata. Any previously stored pages beyond the new
  /// count are removed so the file set always matches the notebook exactly.
  Future<void> save(String id, {required String title, required List<Uint8List> pages}) async {
    final dir = _pagesDir(id);
    await dir.create(recursive: true);
    for (var index = 0; index < pages.length; index++) {
      await _atomicWrite(File('${dir.path}/page-$index.inkp'), pages[index]);
    }
    final existing = await _pageFiles(id);
    for (final stale in existing.where((path) => _pageIndex(path) >= pages.length)) {
      await File(stale).delete();
    }
    await _writeMeta(id, {
      'id': id,
      'title': title,
      'updatedAt': DateTime.now().toUtc().toIso8601String(),
    });
  }

  /// Reads the notebook's page bytes in draw order, for the open flow.
  Future<List<Uint8List>> loadPages(String id) async {
    final paths = await _pageFiles(id);
    return <Uint8List>[for (final path in paths) await File(path).readAsBytes()];
  }

  Future<String> titleOf(String id) async => (await _readMeta(id))?['title'] as String? ?? 'Untitled';

  Future<void> rename(String id, String title) async {
    final meta = await _readMeta(id);
    if (meta == null) return;
    meta['title'] = title;
    meta['updatedAt'] = DateTime.now().toUtc().toIso8601String();
    await _writeMeta(id, meta);
  }

  /// Deletes a notebook. A `.deleted` tombstone rename mirrors the Rust store:
  /// the directory is marked first, then removed, so a crash mid-delete leaves
  /// an unreachable (and next-`open`-cleanable) directory rather than a
  /// half-populated one.
  Future<void> delete(String id) async {
    final dir = _dir(id);
    if (!await dir.exists()) return;
    final tombstone = Directory('${dir.path}.deleted');
    if (await tombstone.exists()) {
      await tombstone.delete(recursive: true);
    }
    await dir.rename(tombstone.path);
    await tombstone.delete(recursive: true);
  }

  Future<Map<String, Object?>?> _readMeta(String id) async {
    final file = _metaFile(id);
    if (!await file.exists()) return null;
    try {
      final decoded = jsonDecode(await file.readAsString());
      return decoded is Map<String, dynamic> ? decoded : null;
    } catch (_) {
      return null;
    }
  }

  Future<void> _writeMeta(String id, Map<String, Object?> meta) async {
    await _atomicWrite(_metaFile(id), Uint8List.fromList(utf8.encode(jsonEncode(meta))));
  }

  /// Sorted, page-indexed `.inkp` file paths (index order, not lexical, so
  /// page-10 follows page-9).
  Future<List<String>> _pageFiles(String id) async {
    final dir = _pagesDir(id);
    if (!await dir.exists()) return <String>[];
    final paths = <String>[];
    await for (final entity in dir.list()) {
      if (entity is File && entity.path.endsWith('.inkp') && !entity.path.endsWith('.tmp')) {
        paths.add(entity.path);
      }
    }
    paths.sort((a, b) => _pageIndex(a).compareTo(_pageIndex(b)));
    return paths;
  }

  static Future<void> _atomicWrite(File file, List<int> bytes) async {
    final tmp = File('${file.path}.tmp');
    final raf = await tmp.open(mode: FileMode.write);
    try {
      await raf.writeFrom(bytes is Uint8List ? bytes : Uint8List.fromList(bytes));
      await raf.flush();
    } finally {
      await raf.close();
    }
    await tmp.rename(file.path);
  }

  static int _pageIndex(String path) {
    final name = _basename(path);
    final match = RegExp(r'page-(\d+)\.inkp$').firstMatch(name);
    return match == null ? -1 : int.parse(match.group(1)!);
  }

  static String _basename(String path) {
    final index = path.lastIndexOf(RegExp(r'[\\/]'));
    return index < 0 ? path : path.substring(index + 1);
  }
}

/// A notebook row for the home list.
class NotebookSummary {
  const NotebookSummary({
    required this.id,
    required this.title,
    required this.updatedAt,
    required this.pageCount,
  });

  final String id;
  final String title;
  final DateTime updatedAt;
  final int pageCount;
}

/// A RFC-4122 v4 UUID built from the OS CSPRNG, so notebook/page ids do not
/// need the `uuid` package.
String newUuid() {
  final random = Random.secure();
  final bytes = List<int>.generate(16, (_) => random.nextInt(256));
  bytes[6] = (bytes[6] & 0x0f) | 0x40; // version 4
  bytes[8] = (bytes[8] & 0x3f) | 0x80; // IETF variant
  String hex(int byte) => byte.toRadixString(16).padLeft(2, '0');
  final s = bytes.map(hex).join();
  return '${s.substring(0, 8)}-${s.substring(8, 12)}-${s.substring(12, 16)}'
      '-${s.substring(16, 20)}-${s.substring(20)}';
}
