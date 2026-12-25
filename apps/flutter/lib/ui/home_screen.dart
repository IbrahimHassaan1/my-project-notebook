import 'package:flutter/material.dart';

import '../storage/notebook_store.dart';
import 'notebook_screen.dart';

/// Notebook library: list, create, rename, delete and open. Backed entirely by
/// [NotebookStore] (the engine is only touched once a notebook is opened).
class HomeScreen extends StatefulWidget {
  const HomeScreen({super.key});

  @override
  State<HomeScreen> createState() => _HomeScreenState();
}

class _HomeScreenState extends State<HomeScreen> {
  late final Future<NotebookStore> _storeFuture = NotebookStore.open();

  Future<void> _reload() async {
    final store = await _storeFuture;
    final summaries = await store.list();
    if (!mounted) return;
    setState(() => _summaries = summaries);
  }

  List<NotebookSummary> _summaries = const <NotebookSummary>[];

  @override
  void initState() {
    super.initState();
    _storeFuture.then((_) => _reload());
  }

  Future<void> _create() async {
    final title = await _promptTitle(initial: 'Untitled notebook');
    if (title == null || title.trim().isEmpty) return;
    final store = await _storeFuture;
    final id = await store.create(title.trim());
    if (!mounted) return;
    await Navigator.of(context).push(
      MaterialPageRoute<void>(builder: (_) => NotebookScreen(store: store, notebookId: id, title: title.trim())),
    );
    await _reload();
  }

  Future<void> _rename(NotebookSummary summary) async {
    final title = await _promptTitle(initial: summary.title);
    if (title == null || title.trim().isEmpty) return;
    final store = await _storeFuture;
    await store.rename(summary.id, title.trim());
    await _reload();
  }

  Future<void> _delete(NotebookSummary summary) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Delete notebook?'),
        content: Text('“${summary.title}” and all its pages will be removed.'),
        actions: <Widget>[
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(context, true), child: const Text('Delete')),
        ],
      ),
    );
    if (confirmed != true) return;
    final store = await _storeFuture;
    await store.delete(summary.id);
    await _reload();
  }

  Future<void> _open(NotebookSummary summary) async {
    final store = await _storeFuture;
    if (!mounted) return;
    await Navigator.of(context).push(
      MaterialPageRoute<void>(builder: (_) => NotebookScreen(store: store, notebookId: summary.id, title: summary.title)),
    );
    await _reload();
  }

  Future<String?> _promptTitle({String initial = ''}) => showDialog<String>(
        context: context,
        builder: (context) => _TitleDialog(initial: initial),
      );

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Inkfinity')),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: _create,
        icon: const Icon(Icons.add),
        label: const Text('New notebook'),
      ),
      body: FutureBuilder<NotebookStore>(
        future: _storeFuture,
        builder: (context, snapshot) {
          if (snapshot.connectionState != ConnectionState.done) {
            return const Center(child: CircularProgressIndicator());
          }
          if (_summaries.isEmpty) {
            return const Center(
              child: Text('No notebooks yet.\nTap “New notebook” to start.'),
            );
          }
          return ListView.separated(
            itemCount: _summaries.length,
            separatorBuilder: (_, _) => const Divider(height: 1),
            itemBuilder: (context, index) {
              final summary = _summaries[index];
              return ListTile(
                leading: const Icon(Icons.book),
                title: Text(summary.title),
                subtitle: Text('${summary.pageCount} page(s) · ${_formatDate(summary.updatedAt)}'),
                onTap: () => _open(summary),
                trailing: PopupMenuButton<String>(
                  onSelected: (value) => switch (value) {
                    'rename' => _rename(summary),
                    'delete' => _delete(summary),
                    _ => null,
                  },
                  itemBuilder: (context) => const <PopupMenuEntry<String>>[
                    PopupMenuItem<String>(value: 'rename', child: Text('Rename')),
                    PopupMenuItem<String>(value: 'delete', child: Text('Delete')),
                  ],
                ),
              );
            },
          );
        },
      ),
    );
  }

  static String _formatDate(DateTime date) {
    final local = date.toLocal();
    String two(int value) => value.toString().padLeft(2, '0');
    return '${local.year}-${two(local.month)}-${two(local.day)} '
        '${two(local.hour)}:${two(local.minute)}';
  }
}

class _TitleDialog extends StatefulWidget {
  const _TitleDialog({required this.initial});

  final String initial;

  @override
  State<_TitleDialog> createState() => _TitleDialogState();
}

class _TitleDialogState extends State<_TitleDialog> {
  late final TextEditingController _controller = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Notebook title'),
      content: TextField(
        controller: _controller,
        autofocus: true,
        onSubmitted: (value) => Navigator.pop(context, value),
        decoration: const InputDecoration(border: OutlineInputBorder()),
      ),
      actions: <Widget>[
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        FilledButton(
          onPressed: () => Navigator.pop(context, _controller.text),
          child: const Text('OK'),
        ),
      ],
    );
  }
}
