import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:desktop_drop/desktop_drop.dart';
import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show Clipboard, ClipboardData;

const accent = Color(0xFF2AB8D8);
const levels = ['FAST', 'INTERMEDIATE', 'AVERAGE', 'HARD'];

void main() => runApp(const SwitchToolsApp());

class SwitchToolsApp extends StatelessWidget {
  const SwitchToolsApp({super.key, this.startBackend = true});

  /// False in widget tests, where spawning the real backend is not wanted.
  final bool startBackend;

  @override
  Widget build(BuildContext context) {
    final scheme = ColorScheme.fromSeed(
      seedColor: accent,
      brightness: Brightness.dark,
    );
    return MaterialApp(
      title: 'Switch Tools',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(
        useMaterial3: true,
        colorScheme: scheme,
        scaffoldBackgroundColor: const Color(0xFF14161C),
        cardTheme: CardThemeData(
          color: const Color(0xFF171B21),
          shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
        ),
        inputDecorationTheme: InputDecorationTheme(
          filled: true,
          fillColor: const Color(0xFF10131A),
          border: OutlineInputBorder(
            borderRadius: BorderRadius.circular(10),
            borderSide: BorderSide(color: ColorScheme.fromSeed(seedColor: accent, brightness: Brightness.dark).outlineVariant),
          ),
        ),
      ),
      home: HomePage(startBackend: startBackend),
    );
  }
}

// ---------- tool registry (mirrors the Rust DEFS table) ----------

enum Kind {
  simple,
  split,
  merge,
  update,
  xciToNsp,
  compress,
  decompress,
  extractFw,
  extractSave,
  fat32,
  nro,
}

class ToolDef {
  const ToolDef({
    required this.id,
    required this.label,
    required this.group,
    required this.desc,
    required this.filterName,
    required this.exts,
    required this.multiple,
    required this.feature,
    required this.gateTool,
    required this.kind,
    required this.icon,
    this.flag = false,
  });

  final String id;
  final String label;
  final String group;
  final String desc;
  final String filterName;
  final List<String> exts;
  final bool multiple;
  final String feature;
  final String? gateTool;
  final Kind kind;
  final IconData icon;

  /// isXci for split/merge/update/compress, isXcz for decompress.
  final bool flag;
}

const defs = <ToolDef>[
  ToolDef(id: 'patchXci', icon: Icons.healing_outlined, label: 'Patch XCI', group: 'XCI', desc: 'Patches an XCI to run on lower firmware.', filterName: 'XCI', exts: ['xci'], multiple: false, feature: 'patch-xci', gateTool: 'squirrel', kind: Kind.simple),
  ToolDef(id: 'xciSplit', icon: Icons.call_split, label: 'XCI split', group: 'XCI', desc: 'Splits an XCI into parts below 4 GiB (FAT32 limit).', filterName: 'XCI', exts: ['xci'], multiple: true, feature: '', gateTool: null, kind: Kind.split, flag: true),
  ToolDef(id: 'xciMerge', icon: Icons.merge_type, label: 'XCI merge', group: 'XCI', desc: 'Merges the split parts back into one file.', filterName: 'Parts', exts: ['xc0', '00'], multiple: false, feature: '', gateTool: null, kind: Kind.merge, flag: true),
  ToolDef(id: 'updateXci', icon: Icons.update, label: 'Update XCI', group: 'XCI', desc: 'Applies update and/or DLC NSPs onto a base file.', filterName: 'XCI', exts: ['xci'], multiple: false, feature: '', gateTool: null, kind: Kind.update, flag: true),
  ToolDef(id: 'xciToNsp', icon: Icons.swap_horiz, label: 'XCI to NSP', group: 'XCI', desc: 'Converts an XCI into an NSP file.', filterName: 'XCI', exts: ['xci'], multiple: false, feature: '', gateTool: '4nxci', kind: Kind.xciToNsp),
  ToolDef(id: 'compressXci', icon: Icons.compress, label: 'XCI to XCZ', group: 'XCI', desc: 'Compresses XCI files to XCZ.', filterName: 'XCI', exts: ['xci'], multiple: true, feature: '', gateTool: 'squirrel', kind: Kind.compress, flag: true),
  ToolDef(id: 'decompressXcz', icon: Icons.unarchive, label: 'XCZ to XCI', group: 'XCI', desc: 'Decompresses XCZ files back to XCI.', filterName: 'XCZ', exts: ['xcz'], multiple: true, feature: '', gateTool: 'squirrel', kind: Kind.decompress, flag: true),
  ToolDef(id: 'extractFw', icon: Icons.memory, label: 'Extract FW', group: 'XCI', desc: 'Extracts the firmware update from an XCI file.', filterName: 'XCI', exts: ['xci'], multiple: false, feature: '', gateTool: 'hactool', kind: Kind.extractFw),
  ToolDef(id: 'patchNsp', icon: Icons.healing_outlined, label: 'Patch NSP', group: 'NSP', desc: 'Patches an NSP to run on lower firmware.', filterName: 'NSP', exts: ['nsp'], multiple: false, feature: 'patch-nsp', gateTool: 'renxpack', kind: Kind.simple),
  ToolDef(id: 'nspSplit', icon: Icons.call_split, label: 'NSP split', group: 'NSP', desc: 'Splits an NSP into parts below 4 GiB (FAT32 limit).', filterName: 'NSP', exts: ['nsp'], multiple: true, feature: '', gateTool: null, kind: Kind.split),
  ToolDef(id: 'nspMerge', icon: Icons.merge_type, label: 'NSP merge', group: 'NSP', desc: 'Merges the split parts back into one file.', filterName: 'Parts', exts: ['00'], multiple: false, feature: '', gateTool: null, kind: Kind.merge),
  ToolDef(id: 'updateNsp', icon: Icons.update, label: 'Update NSP', group: 'NSP', desc: 'Applies update and/or DLC onto a base NSP.', filterName: 'NSP', exts: ['nsp'], multiple: false, feature: '', gateTool: null, kind: Kind.update),
  ToolDef(id: 'nspToXci', icon: Icons.swap_horiz, label: 'NSP to XCI', group: 'NSP', desc: 'Converts an NSP into an XCI file.', filterName: 'NSP', exts: ['nsp'], multiple: false, feature: 'nsp-to-xci', gateTool: 'squirrel', kind: Kind.simple),
  ToolDef(id: 'compressNsp', icon: Icons.compress, label: 'NSP to NSZ', group: 'NSP', desc: 'Compresses NSP files to NSZ.', filterName: 'NSP', exts: ['nsp'], multiple: true, feature: '', gateTool: 'squirrel', kind: Kind.compress),
  ToolDef(id: 'decompressNsz', icon: Icons.unarchive, label: 'NSZ to NSP', group: 'NSP', desc: 'Decompresses NSZ files back to NSP.', filterName: 'NSZ', exts: ['nsz'], multiple: true, feature: '', gateTool: 'squirrel', kind: Kind.decompress),
  ToolDef(id: 'fat32', icon: Icons.usb, label: 'Fat32 Format', group: 'MISC', desc: 'Formats a USB device to FAT32 (all sizes). ERASES ALL DATA on it.', filterName: '', exts: [], multiple: false, feature: '', gateTool: null, kind: Kind.fat32),
  ToolDef(id: 'extractSave', icon: Icons.save_outlined, label: 'Extract Save', group: 'MISC', desc: 'Extracts savegames from an eMMC / User partition dump (into tmpout/).', filterName: 'Save', exts: ['sav', 'bin', 'dat'], multiple: true, feature: '', gateTool: 'hactool', kind: Kind.extractSave),
  ToolDef(id: 'nro', icon: Icons.launch, label: 'NRO forwarder', group: 'MISC', desc: 'Creates a forwarder NSP that boots an NRO (homebrew or RetroArch core).', filterName: 'JPG', exts: ['jpg', 'jpeg'], multiple: false, feature: '', gateTool: 'hacbrewpack', kind: Kind.nro),
];

ToolDef defOf(String id) => defs.firstWhere((d) => d.id == id);

class UsbDev {
  const UsbDev(this.mountpoint, this.label, this.freeMb);
  final String mountpoint;
  final String label;
  final int freeMb;
}

class Action {
  const Action(this.request, this.conflicts, {this.title, this.confirmLabel = 'Overwrite and continue'});
  final Map<String, dynamic> request;
  final List<String> conflicts;
  final String? title;
  final String confirmLabel;
}

// ---------- Rust backend over JSON lines ----------

class Backend {
  Process? _p;
  void Function(Map<String, dynamic>)? onEvent;

  static String path() {
    final env = Platform.environment['SAK_BACKEND'];
    if (env != null && env.isNotEmpty) return env;
    final dir = File(Platform.resolvedExecutable).parent.path;
    return '$dir/sak-backend';
  }

  Future<void> start() async {
    _p = await Process.start(path(), ['--backend']);
    _p!.stderr.listen((_) {});
    _p!.stdout
        .transform(utf8.decoder)
        .transform(const LineSplitter())
        .listen((line) {
      if (line.trim().isEmpty) return;
      try {
        onEvent?.call(jsonDecode(line) as Map<String, dynamic>);
      } catch (_) {}
    });
  }

  void send(Map<String, dynamic> m) {
    _p?.stdin.writeln(jsonEncode(m));
  }

  void dispose() {
    _p?.stdin.close();
    _p?.kill();
  }
}

// ---------- helpers ----------

String shortPath(String p) {
  final name = File(p).uri.pathSegments.isEmpty ? p : File(p).uri.pathSegments.last;
  return name.isEmpty ? p : name;
}

String? fileSize(String path) {
  try {
    final bytes = File(path).statSync().size;
    const gb = 1024.0 * 1024.0 * 1024.0;
    const mb = 1024.0 * 1024.0;
    if (bytes >= gb) return '${(bytes / gb).toStringAsFixed(2)} GB';
    return '${(bytes / mb).toStringAsFixed(1)} MB';
  } catch (_) {
    return null;
  }
}

bool validTitleId(String id) =>
    id.length == 16 && RegExp(r'^[0-9a-fA-F]{16}$').hasMatch(id);

String fmtElapsed(Duration d) {
  final millis = d.inMilliseconds;
  if (millis < 1000) return '$millis ms';
  final secs = millis ~/ 1000;
  if (secs >= 60) return '${secs ~/ 60} minutes ${secs % 60} seconds';
  if (millis < 10000) return '${(millis / 1000).toStringAsFixed(1)} seconds';
  return '$secs seconds';
}

String replaceCI(String hay, String needle, String rep) {
  final idx = hay.toLowerCase().indexOf(needle.toLowerCase());
  if (idx < 0) return hay;
  return hay.substring(0, idx) + rep + hay.substring(idx + needle.length);
}

String withExtension(String path, String ext) {
  final slash = math.max(path.lastIndexOf('/'), path.lastIndexOf(r'\'));
  final dot = path.lastIndexOf('.');
  if (dot > slash) return '${path.substring(0, dot)}.$ext';
  return '$path.$ext';
}

String generateTitleId() {
  final rnd = DateTime.now().microsecondsSinceEpoch;
  return rnd.toRadixString(16).padLeft(16, '0').substring(0, 16).toUpperCase();
}

// ---------- app ----------

class HomePage extends StatefulWidget {
  const HomePage({super.key, this.startBackend = true});

  final bool startBackend;

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  final backend = Backend();
  final scrollCtrl = ScrollController();

  String sel = 'xciSplit';
  List<String> files = [];
  List<String> updates = [];
  bool usbOn = false;
  int usbSel = 0;
  int pathSel = 0;
  bool trim = false;
  bool splitChk = false;
  int levelSel = 2;
  int fmtSel = 0;
  bool shots = false;
  bool video = false;
  bool nologo = false;
  bool? core;
  String? icon;

  final appNameCtrl = TextEditingController(text: 'TITLE NAME');
  final authorCtrl = TextEditingController(text: 'AUTHOR');
  final versionCtrl = TextEditingController(text: '1.0');
  final titleIdCtrl = TextEditingController();
  final nroPathCtrl = TextEditingController(text: '/switch/App-Dir/App.nro');
  final romPathCtrl = TextEditingController(text: '/retroarch/roms/ROMNAME.extension');

  bool keysFound = false;
  String appVersion = '0.7.17';
  String appDir = '';
  List<UsbDev> usb = [];

  bool running = false;
  double pct = 0;
  String stateText = '';
  List<String> log = [];
  Stopwatch? stopwatch;
  Timer? elapsedTimer;
  String? dragSlot;

  ToolDef get def => defOf(sel);

  @override
  void initState() {
    super.initState();
    backend.onEvent = _onEvent;
    if (!widget.startBackend) return;
    backend.start().then((_) {
      backend.send({'kind': 'info'});
      backend.send({'kind': 'config_get'});
    }).catchError((e) {
      if (mounted) {
        setState(() => log.add('backend not found: ${Backend.path()} ($e)'));
      }
    });
  }

  @override
  void dispose() {
    elapsedTimer?.cancel();
    backend.dispose();
    scrollCtrl.dispose();
    super.dispose();
  }

  void _remember() {
    backend.send({
      'kind': 'config_save',
      'config': {
        'usb_on': usbOn,
        'usb_sel': usbSel,
        'path_sel': pathSel,
        'trim': trim,
        'split_chk': splitChk,
        'level_sel': levelSel,
      },
    });
  }

  void _autoscroll() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (scrollCtrl.hasClients) {
        scrollCtrl.animateTo(
          scrollCtrl.position.maxScrollExtent,
          duration: const Duration(milliseconds: 200),
          curve: Curves.easeOut,
        );
      }
    });
  }

  void _onEvent(Map<String, dynamic> m) {
    if (!mounted) return;
    switch (m['type']) {
      case 'info':
        setState(() {
          keysFound = m['keys']?['found'] == true;
          appVersion = m['version'] as String? ?? appVersion;
          appDir = m['app_dir'] as String? ?? '';
          usb = [
            for (final e in (m['usb'] as List? ?? []))
              UsbDev(e['mountpoint'] as String, e['label'] as String, e['free_mb'] as int),
          ];
        });
      case 'config':
        final c = m['config'] as Map<String, dynamic>?;
        if (c != null) {
          setState(() {
            usbOn = c['usb_on'] as bool? ?? usbOn;
            usbSel = c['usb_sel'] as int? ?? usbSel;
            pathSel = c['path_sel'] as int? ?? pathSel;
            trim = c['trim'] as bool? ?? trim;
            splitChk = c['split_chk'] as bool? ?? splitChk;
            levelSel = math.min(c['level_sel'] as int? ?? levelSel, 3);
          });
        }
      case 'progress':
        final st = m['state'] as String? ?? '';
        if (st.startsWith('LOG: ')) {
          final line = st.substring(5).trim();
          if (line.isNotEmpty) {
            setState(() => log.add(line));
            _autoscroll();
          }
        } else {
          setState(() {
            pct = ((m['pct'] as num?) ?? 0) / 100.0;
            stateText = st;
          });
        }
      case 'done':
        final elapsed = stopwatch != null ? fmtElapsed(stopwatch!.elapsed) : '';
        elapsedTimer?.cancel();
        setState(() {
          running = false;
          pct = 0;
          stateText = '';
        });
        if (m['missing'] == true) {
          _showMissing(m);
        } else {
          setState(() {
            for (final msg in (m['messages'] as List? ?? [])) {
              for (final line in msg.toString().split('\n')) {
                if (line.isNotEmpty) log.add(line);
              }
            }
            log.add('Needed time $elapsed.');
          });
          _autoscroll();
        }
    }
  }

  void _showMissing(Map<String, dynamic> m) {
    showDialog<void>(
      context: context,
      builder: (_) => AlertDialog(
        title: Text(running ? '' : 'Command ready'),
        content: SelectableText(
          'This tool is not installed yet.\n\nCommand that will run:\n\n${m['command']}\n\nPlace the Linux build of ${m['tool']} in the bin folder to enable this feature.',
        ),
        actions: [
          FilledButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('OK'),
          ),
        ],
      ),
    );
  }

  void _showKeysMissing(String tool) {
    showDialog<void>(
      context: context,
      builder: (_) => AlertDialog(
        title: Text('$tool - keys.dat/prod.keys missing'),
        content: const Text('Place your keys.dat or prod.keys inside the bin folder to use this feature!'),
        actions: [
          FilledButton(onPressed: () => Navigator.pop(context), child: const Text('OK')),
        ],
      ),
    );
  }

  void _select(String id) {
    final d = defOf(id);
    if (d.gateTool != null && !keysFound) {
      _showKeysMissing(d.gateTool!);
      return;
    }
    setState(() {
      sel = id;
      files = [];
      updates = [];
      icon = null;
      core = null;
      log = [];
      pct = 0;
      stateText = '';
      if (d.kind == Kind.nro) {
        appNameCtrl.text = 'TITLE NAME';
        authorCtrl.text = 'AUTHOR';
        versionCtrl.text = '1.0';
        nroPathCtrl.text = '/switch/App-Dir/App.nro';
        romPathCtrl.text = '/retroarch/roms/ROMNAME.extension';
        titleIdCtrl.text = generateTitleId();
      }
      if (d.kind == Kind.fat32) {
        backend.send({'kind': 'info'});
      }
    });
  }

  String? usbDest(List<String> paths) {
    if (!usbOn || usb.isEmpty) return null;
    final dev = usb[usbSel.clamp(0, usb.length - 1)];
    final sub = paths[math.min(pathSel, paths.length - 1)];
    if (sub == 'SD root') return dev.mountpoint;
    return '${dev.mountpoint}/${sub.replaceAll(r'\', '/')}';
  }

  List<String> usbItems() => usb.isEmpty
      ? ['(no devices)']
      : [for (final d in usb) '${d.label} (${(d.freeMb / 1024).toStringAsFixed(1)}GB)'];

  List<String> outputConflicts(String ext) => [
        for (final f in files)
          if (File(withExtension(f, ext)).existsSync()) withExtension(f, ext),
      ];

  String destDirForSplit(String? dest) => dest ?? (appDir.isNotEmpty ? appDir : '.');

  List<String> splitConflicts(String? dest) {
    final isXci = def.flag;
    final dir = destDirForSplit(dest);
    final out = <String>[];
    for (final f in files) {
      final name = shortPath(f);
      if (isXci) {
        final stem = replaceCI(name, '.xci', '_splitted.xc');
        var idx = 0;
        while (true) {
          final p = '$dir/$stem$idx';
          if (!File(p).existsSync()) break;
          out.add(p);
          idx++;
        }
      } else {
        final stem = replaceCI(name.replaceAll(' ', '_'), '.nsp', '_splitted.nsp');
        final folder = Directory('$dir/$stem');
        if (folder.existsSync()) out.add(folder.path);
      }
    }
    return out;
  }

  String? mergeOutputPath(String input, String kind) {
    final file = File(input);
    final dir = file.parent.path;
    final name = shortPath(input);
    final lower = name.toLowerCase();
    final isNsp = kind == 'nsp';
    String display;
    if (lower.contains('xc0') || lower.contains('xci.00')) {
      display = name;
    } else {
      display = shortPath(dir);
    }
    final outDir = isNsp ? Directory(dir).parent.path : dir;
    String outName;
    if (isNsp) {
      var n = replaceCI(display, '.nsp', '_merged.nsp').replaceAll('splitted_', '');
      if (!n.toLowerCase().contains('.nsp')) n = '${n}_merged.nsp';
      outName = n;
    } else {
      var n = replaceCI(name, '.xc0', '_merged.xci');
      n = replaceCI(n, '.xci.00', '_merged.xci');
      n = replaceCI(n, '.xci', '_merged.xci');
      outName = n.replaceAll('_merged_merged', '_merged');
    }
    return '$outDir/$outName';
  }

  Action? buildAction() {
    final d = def;
    Map<String, dynamic> toolReq(String feature, List<String> inputs, Map<String, dynamic> opts) =>
        {'kind': 'tool', 'feature': feature, 'inputs': inputs, 'opts': opts};

    switch (d.kind) {
      case Kind.simple:
        if (files.isEmpty) return null;
        return Action(toolReq(d.feature, files, {}), const []);
      case Kind.split:
        if (files.isEmpty) return null;
        final paths = d.flag
            ? ['SD root', r'switch\xci', r'sxos\xci']
            : ['nsp', r'switch\nsp', r'sxos\nsp'];
        final dest = usbDest(paths);
        return Action(
          {'kind': 'split', 'request': {'inputs': files, 'dest': dest, 'trim': trim}},
          splitConflicts(dest),
        );
      case Kind.merge:
        if (files.isEmpty) return null;
        final kind = d.flag ? 'xci' : 'nsp';
        final out = mergeOutputPath(files.first, kind);
        final conflicts = (out != null && File(out).existsSync()) ? [out] : <String>[];
        return Action({'kind': 'merge', 'request': {'input': files.first, 'kind': kind}}, conflicts);
      case Kind.update:
        if (files.isEmpty || updates.isEmpty) return null;
        return Action(
          toolReq(d.flag ? 'update-xci' : 'update-nsp', [...files, ...updates], {}),
          const [],
        );
      case Kind.xciToNsp:
        if (files.isEmpty) return null;
        return Action(
          toolReq('xci-to-nsp', files, {
            'split': splitChk,
            'dest': usbOn ? usbDest(['nsp', r'switch\nsp', r'sxos\nsp']) : null,
          }),
          const [],
        );
      case Kind.compress:
        if (files.isEmpty) return null;
        final ext = d.flag ? 'xcz' : 'nsz';
        return Action(
          toolReq('compress', files, {'level': levels[levelSel], 'ext': ext}),
          outputConflicts(ext),
        );
      case Kind.decompress:
        if (files.isEmpty) return null;
        final ext = d.flag ? 'xci' : 'nsp';
        return Action(toolReq('decompress', files, {}), outputConflicts(ext));
      case Kind.extractFw:
        if (files.isEmpty) return null;
        return Action(toolReq('extract-fw', files, {}), const []);
      case Kind.extractSave:
        if (files.isEmpty) return null;
        return Action(toolReq('extract-save', files, {'outdir': 'tmpout'}), const []);
      case Kind.fat32:
        if (usb.isEmpty) return null;
        final dev = usb[fmtSel.clamp(0, usb.length - 1)];
        final label = '${dev.label} (${(dev.freeMb / 1024).toStringAsFixed(1)}GB)';
        return Action(
          {'kind': 'fat32', 'request': {'mountpoint': dev.mountpoint, 'label': label}},
          ['ERASE ALL DATA on $label?'],
          title: 'Format device?',
          confirmLabel: 'Format it!',
        );
      case Kind.nro:
        if (core == null || !validTitleId(titleIdCtrl.text)) return null;
        return Action(
          toolReq('nro-forwarder', [icon ?? ''], {
            'appname': appNameCtrl.text,
            'titleid': titleIdCtrl.text,
            'author': authorCtrl.text,
            'version': versionCtrl.text,
            'nologo': nologo,
            'screenshots': shots,
            'videocapture': video,
            'mode': core! ? 'core' : 'nro',
            'path': nroPathCtrl.text,
            'rompath': romPathCtrl.text,
          }),
          const [],
        );
    }
  }

  String runLabel() {
    final d = def;
    switch (d.kind) {
      case Kind.simple:
        return d.label;
      case Kind.split:
        return 'Split files';
      case Kind.merge:
        return 'Merge parts';
      case Kind.update:
        return 'Update file';
      case Kind.xciToNsp:
        return 'Convert to NSP';
      case Kind.compress:
        return 'Compress to ${d.flag ? 'XCZ' : 'NSZ'}';
      case Kind.decompress:
        return 'Decompress to ${d.flag ? 'XCI' : 'NSP'}';
      case Kind.extractFw:
        return 'Extract firmware';
      case Kind.extractSave:
        return 'Extract saves';
      case Kind.fat32:
        return 'Format device…';
      case Kind.nro:
        return 'Create forwarder';
    }
  }

  void _execute(Map<String, dynamic> req) {
    setState(() {
      log = [];
      running = true;
      pct = 0;
      stateText = '';
      stopwatch = Stopwatch()..start();
      elapsedTimer?.cancel();
      elapsedTimer = Timer.periodic(const Duration(milliseconds: 300), (_) {
        if (mounted) setState(() {});
      });
    });
    backend.send(req);
  }

  Future<void> _run() async {
    if (running) return;
    final a = buildAction();
    if (a == null) return;
    if (a.conflicts.isEmpty) {
      _execute(a.request);
      return;
    }
    final ok = await showDialog<bool>(
      context: context,
      builder: (_) => AlertDialog(
        title: Text(a.title ?? def.label),
        content: SizedBox(
          width: 420,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                a.title == null
                    ? 'Output already exists and will be overwritten:'
                    : 'This cannot be undone:',
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
              const SizedBox(height: 8),
              for (final line in a.conflicts)
                SelectableText(line, style: const TextStyle(fontFamily: 'monospace', fontSize: 12)),
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: Text(a.confirmLabel),
          ),
        ],
      ),
    );
    if (ok == true) _execute(a.request);
  }

  Future<void> _choose(String slot) async {
    final (name, exts, multiple) = slot == 'updates'
        ? ('NSP/NSZ', ['nsp', 'nsz'], true)
        : (def.filterName, def.exts, def.multiple);
    final List<String> paths;
    if (multiple) {
      final res = await FilePicker.pickFiles(
        type: FileType.custom,
        allowedExtensions: exts,
      );
      paths = [for (final f in res) if (f.path != null) f.path!];
    } else {
      final f = await FilePicker.pickFiles(
        type: FileType.custom,
        allowedExtensions: exts,
      );
      paths = [for (final x in f.take(1)) if (x.path != null) x.path!];
    }
    if (paths.isEmpty) return;
    setState(() {
      if (slot == 'updates') {
        updates = paths;
      } else {
        files = paths;
      }
    });
  }

  void _onDrop(List<String> paths, String slot) {
    final exts = slot == 'updates' ? ['nsp', 'nsz'] : def.exts;
    final filtered = [
      for (final p in paths)
        if (exts.any((e) => p.toLowerCase().endsWith('.$e'))) p,
    ];
    if (filtered.isEmpty) return;
    final multiple = slot == 'updates' ? true : def.multiple;
    setState(() {
      if (slot == 'updates') {
        updates = multiple ? filtered : filtered.take(1).toList();
      } else {
        files = multiple ? filtered : filtered.take(1).toList();
      }
    });
  }

  // ---------- build ----------

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      body: Column(
        children: [
          Expanded(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                _sidebar(),
                Expanded(
                  child: LayoutBuilder(
                    builder: (context, constraints) {
                      final wide = constraints.maxWidth > 980;
                      final form = SingleChildScrollView(
                        padding: const EdgeInsets.fromLTRB(20, 18, 20, 12),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            _titleBlock(),
                            const SizedBox(height: 16),
                            _form(),
                            const SizedBox(height: 8),
                          ],
                        ),
                      );
                      if (wide) {
                        return Row(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            Expanded(child: form),
                            SizedBox(width: 360, child: _console()),
                          ],
                        );
                      }
                      return Column(
                        children: [
                          Expanded(child: form),
                          SizedBox(height: 200, child: _console()),
                        ],
                      );
                    },
                  ),
                ),
              ],
            ),
          ),
          _statusBar(),
        ],
      ),
    );
  }

  Widget _sidebar() {
    final cs = Theme.of(context).colorScheme;
    return Container(
      width: 236,
      decoration: BoxDecoration(
        color: const Color(0xFF101218),
        border: Border(right: BorderSide(color: cs.outlineVariant)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(14, 18, 14, 10),
            child: Row(
              children: [
                ClipRRect(
                  borderRadius: BorderRadius.circular(9),
                  child: Image.asset('assets/icon.png', width: 36, height: 36),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          const Flexible(
                            child: Text('Switch Tools',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(fontWeight: FontWeight.w800, fontSize: 15)),
                          ),
                          const SizedBox(width: 6),
                          Container(
                            padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 1),
                            decoration: BoxDecoration(
                              color: accent.withValues(alpha: 0.18),
                              borderRadius: BorderRadius.circular(4),
                            ),
                            child: Text('v$appVersion',
                                style: TextStyle(
                                    fontSize: 9,
                                    color: accent,
                                    fontWeight: FontWeight.w700)),
                          ),
                        ],
                      ),
                      const SizedBox(height: 2),
                      Row(
                        children: [
                          Container(
                            width: 7,
                            height: 7,
                            decoration: BoxDecoration(
                              shape: BoxShape.circle,
                              color: keysFound ? const Color(0xFF7CBD7C) : cs.error,
                            ),
                          ),
                          const SizedBox(width: 5),
                          Flexible(
                            child: Text(keysFound ? 'prod.keys OK' : 'prod.keys missing',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                    fontSize: 11,
                                    color: keysFound
                                        ? const Color(0xFF7CBD7C)
                                        : cs.onSurfaceVariant)),
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
          Expanded(
            child: ListView(
              padding: const EdgeInsets.symmetric(horizontal: 10),
              children: [
                for (final group in ['XCI', 'NSP', 'MISC']) ...[
                  Padding(
                    padding: const EdgeInsets.fromLTRB(8, 12, 8, 5),
                    child: Text(group,
                        style: TextStyle(
                            fontSize: 11,
                            letterSpacing: 1.2,
                            fontWeight: FontWeight.w700,
                            color: cs.onSurfaceVariant)),
                  ),
                  for (final d in defs.where((x) => x.group == group))
                    Padding(
                      padding: const EdgeInsets.only(bottom: 2),
                      child: InkWell(
                        borderRadius: BorderRadius.circular(10),
                        onTap: () => _select(d.id),
                        child: Container(
                          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
                          decoration: BoxDecoration(
                            color: sel == d.id ? accent : Colors.transparent,
                            borderRadius: BorderRadius.circular(10),
                          ),
                          child: Row(
                            children: [
                              Icon(d.icon,
                                  size: 18,
                                  color: sel == d.id
                                      ? Colors.white
                                      : const Color(0xFF8B949E)),
                              const SizedBox(width: 10),
                              Flexible(
                                child: Text(d.label,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                        color: sel == d.id ? Colors.white : null,
                                        fontSize: 14)),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                ],
              ],
            ),
          ),
          const Divider(height: 1),
          InkWell(
            onTap: _showAbout,
            child: const Padding(
              padding: EdgeInsets.fromLTRB(16, 10, 16, 12),
              child: Row(
                children: [
                  Icon(Icons.info_outline, size: 18, color: Color(0xFF8B949E)),
                  SizedBox(width: 10),
                  Text('About', style: TextStyle(fontSize: 13)),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _aboutRow(String label, String value) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 5),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SizedBox(
            width: 110,
            child: Text(label,
                style: const TextStyle(color: Color(0xFF8B949E), fontSize: 13)),
          ),
          Expanded(child: Text(value, style: const TextStyle(fontSize: 13))),
        ],
      ),
    );
  }

  void _showAbout() {
    final plat = Platform.version.contains('on ')
        ? Platform.version.split('on ').last.replaceAll('"', '').trim()
        : 'linux_x64';
    final dartVer = Platform.version.split(' ').first;
    showDialog<void>(
      context: context,
      builder: (ctx) {
        final cs = Theme.of(ctx).colorScheme;
        return Dialog(
          insetPadding: const EdgeInsets.symmetric(horizontal: 24, vertical: 24),
          shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
          child: SizedBox(
            width: 460,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(24, 22, 24, 14),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      ClipRRect(
                        borderRadius: BorderRadius.circular(10),
                        child: Image.asset('assets/icon.png', width: 44, height: 44),
                      ),
                      const SizedBox(width: 14),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            const Text('Switch Tools',
                                style: TextStyle(
                                    fontSize: 20, fontWeight: FontWeight.w800)),
                            const SizedBox(height: 3),
                            Text('Convert NSP/XCI/NSZ/XCZ without the command line',
                                style: TextStyle(
                                    fontSize: 12.5, color: cs.onSurfaceVariant)),
                          ],
                        ),
                      ),
                      const SizedBox(width: 10),
                      Container(
                        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                        decoration: BoxDecoration(
                          color: accent.withValues(alpha: 0.18),
                          borderRadius: BorderRadius.circular(999),
                        ),
                        child: Text('v$appVersion',
                            style: TextStyle(
                                fontSize: 11, color: accent, fontWeight: FontWeight.w700)),
                      ),
                    ],
                  ),
                  const SizedBox(height: 22),
                  const Text('Details',
                      style: TextStyle(fontSize: 13, fontWeight: FontWeight.w700)),
                  const SizedBox(height: 8),
                  _aboutRow('App', appVersion),
                  _aboutRow('Backend', 'Rust · sak-backend'),
                  _aboutRow('Platform', plat),
                  _aboutRow('Flutter / Dart', 'Dart $dartVer'),
                  _aboutRow('License', 'GPL-3.0 · helpers (own licenses)'),
                  const SizedBox(height: 14),
                  Divider(height: 1, color: cs.outlineVariant.withValues(alpha: 0.6)),
                  const SizedBox(height: 10),
                  Row(
                    children: [
                      const Expanded(
                        child: Text('GPL-3.0 · made by LucianoSkx and contributors',
                            style: TextStyle(fontSize: 12, color: Color(0xFF8B949E))),
                      ),
                      IconButton(
                        icon: const Icon(Icons.copy, size: 18),
                        tooltip: 'Copy summary',
                        onPressed: () async {
                          await Clipboard.setData(ClipboardData(
                              text:
                                  'Switch Tools v$appVersion\nGPL-3.0 · made by LucianoSkx and contributors'));
                          if (!mounted) return;
                          ScaffoldMessenger.of(context).showSnackBar(
                              const SnackBar(content: Text('Summary copied')));
                        },
                      ),
                    ],
                  ),
                  const SizedBox(height: 8),
                  Row(
                    children: [
                      Flexible(
                        child: Tooltip(
                          message: 'Open on GitHub',
                          child: FilledButton(
                            onPressed: () async {
                              try {
                                await Process.start('xdg-open',
                                    ['https://github.com/LucianoSkx/Switch-Tools']);
                              } catch (_) {}
                            },
                            style: FilledButton.styleFrom(
                              shape: const StadiumBorder(),
                              padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
                            ),
                            child: Image.asset('assets/github.png', width: 20, height: 20),
                          ),
                        ),
                      ),
                      const Spacer(),
                      TextButton(
                        onPressed: () => _showLicenses(),
                        child: const Text('Licenses'),
                      ),
                      TextButton(
                        onPressed: () => Navigator.pop(ctx),
                        child: const Text('Close'),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  void _showLicenses() {
    showDialog<void>(
      context: context,
      builder: (ctx) {
        final cs = Theme.of(ctx).colorScheme;
        final divider = Divider(height: 1, color: cs.outlineVariant.withValues(alpha: 0.6));

        Widget licenseRow(IconData icon, String name, String desc, String right) {
          return Padding(
            padding: const EdgeInsets.symmetric(vertical: 10),
            child: Row(
              children: [
                Container(
                  width: 36,
                  height: 36,
                  decoration: BoxDecoration(
                    color: cs.surfaceContainerHigh,
                    borderRadius: BorderRadius.circular(9),
                  ),
                  child: Icon(icon, size: 18, color: accent),
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(name,
                          style: const TextStyle(fontSize: 13.5, fontWeight: FontWeight.w600)),
                      const SizedBox(height: 1),
                      Text(desc,
                          style: TextStyle(
                              fontSize: 12, color: cs.onSurfaceVariant)),
                    ],
                  ),
                ),
                const SizedBox(width: 8),
                Flexible(
                  child: Text(right,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      textAlign: TextAlign.right,
                      style: const TextStyle(
                          fontFamily: 'monospace',
                          fontSize: 11,
                          color: Color(0xFF8B949E))),
                ),
              ],
            ),
          );
        }

        return Dialog(
          insetPadding: const EdgeInsets.symmetric(horizontal: 24, vertical: 24),
          shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
          child: SizedBox(
            width: 460,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(28, 28, 28, 18),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.center,
                children: [
                  ClipRRect(
                    borderRadius: BorderRadius.circular(14),
                    child: Image.asset('assets/icon.png', width: 56, height: 56),
                  ),
                  const SizedBox(height: 14),
                  const Text('Third-party licenses',
                      style: TextStyle(fontSize: 22, fontWeight: FontWeight.w800)),
                  const SizedBox(height: 4),
                  Text('Bundled components and their licenses',
                      textAlign: TextAlign.center,
                      style: TextStyle(fontSize: 13, color: cs.onSurfaceVariant)),
                  const SizedBox(height: 20),
                  Container(
                    width: double.infinity,
                    padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 4),
                    decoration: BoxDecoration(
                      color: const Color(0xFF10131A),
                      borderRadius: BorderRadius.circular(12),
                      border: Border.all(color: cs.outlineVariant),
                    ),
                    child: Column(
                      children: [
                        licenseRow(Icons.handyman_outlined, 'Native helpers',
                            'hactool · 4NXCI · reNXpack · hacBrewPack · hptnacp',
                            'bin/*_LICENSE'),
                        divider,
                        licenseRow(Icons.folder_outlined, 'NSC_BUILDER',
                            'squirrel (ztools)', 'own license'),
                        divider,
                        licenseRow(Icons.compress, 'nsz',
                            'NSZ/XCZ compression (zstd)', 'nsz package'),
                        divider,
                        licenseRow(Icons.flutter_dash, 'Flutter / Dart',
                            'GUI framework', 'BSD-3-Clause'),
                      ],
                    ),
                  ),
                  const SizedBox(height: 14),
                  Text(
                      'Switch Tools is GPL-3.0. The bundled components above keep their own licenses — see bin/*_LICENSE in the portable folder.',
                      textAlign: TextAlign.center,
                      style: TextStyle(
                          fontSize: 12,
                          height: 1.4,
                          color: cs.onSurfaceVariant)),
                  const SizedBox(height: 14),
                  Row(
                    children: [
                      Flexible(
                        child: Tooltip(
                          message: 'Open on GitHub',
                          child: FilledButton(
                            onPressed: () async {
                              try {
                                await Process.start('xdg-open',
                                    ['https://github.com/LucianoSkx/Switch-Tools']);
                              } catch (_) {}
                            },
                            style: FilledButton.styleFrom(
                              shape: const StadiumBorder(),
                              padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
                            ),
                            child: Image.asset('assets/github.png', width: 20, height: 20),
                          ),
                        ),
                      ),
                      const Spacer(),
                      TextButton(
                        onPressed: () => Navigator.pop(ctx),
                        child: const Text('Close'),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _statusBar() {
    final cs = Theme.of(context).colorScheme;
    final text = stateText.isEmpty
        ? 'Ready — ${def.label}'
        : running && stopwatch != null
            ? '$stateText (${fmtElapsed(stopwatch!.elapsed)})'
            : stateText;
    return Container(
      height: 52,
      padding: const EdgeInsets.symmetric(horizontal: 16),
      color: cs.surfaceContainerHigh,
      child: Row(
        children: [
          SizedBox(
            width: 320,
            child: LinearProgressIndicator(
              value: running || pct > 0 ? pct : 0,
              minHeight: 6,
              borderRadius: BorderRadius.circular(3),
            ),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Text(text,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(fontFamily: 'monospace', fontSize: 12, color: Colors.grey)),
          ),
          if (running)
            FilledButton.tonal(
              onPressed: () => backend.send({'kind': 'cancel'}),
              child: const Text('Cancel'),
            ),
        ],
      ),
    );
  }

  Widget _titleBlock() {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Container(
          padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
          decoration: BoxDecoration(
            color: accent.withValues(alpha: 0.16),
            borderRadius: BorderRadius.circular(4),
          ),
          child: Text(def.group,
              style: const TextStyle(fontSize: 11, fontWeight: FontWeight.bold, color: accent)),
        ),
        const SizedBox(height: 6),
        Text(def.label, style: const TextStyle(fontSize: 24, fontWeight: FontWeight.bold)),
        const SizedBox(height: 2),
        Text(def.desc, style: TextStyle(fontSize: 14, color: Theme.of(context).colorScheme.onSurfaceVariant)),
      ],
    );
  }

  Widget _card(String title, Widget child) {
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(title.toUpperCase(), style: TextStyle(fontSize: 12, letterSpacing: 1.2, fontWeight: FontWeight.w700, color: Theme.of(context).colorScheme.onSurfaceVariant)),
            const SizedBox(height: 10),
            child,
          ],
        ),
      ),
    );
  }

  Widget _filesCard(String caption, String slot) {
    final list = slot == 'updates' ? updates : files;
    final multiple = slot == 'updates' ? true : def.multiple;
    final dragging = dragSlot == slot;
    return DropTarget(
      onDragDone: (d) => _onDrop([for (final f in d.files) f.path], slot),
      onDragEntered: (_) => setState(() => dragSlot = slot),
      onDragExited: (_) => setState(() => dragSlot = null),
      child: Card(
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(12),
          side: BorderSide(color: dragging ? accent : Theme.of(context).colorScheme.outlineVariant, width: 1.5),
        ),
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  Text(caption.toUpperCase(),
                      style: TextStyle(fontSize: 12, letterSpacing: 1.2, fontWeight: FontWeight.w700, color: Theme.of(context).colorScheme.onSurfaceVariant)),
                  const Spacer(),
                  OutlinedButton(
                    style: OutlinedButton.styleFrom(shape: const StadiumBorder()),
                    onPressed: running ? null : () => _choose(slot),
                    child: Text(multiple ? 'Choose files…' : 'Choose file…'),
                  ),
                ],
              ),
              const SizedBox(height: 8),
              if (list.isEmpty)
                const Text('No file selected', style: TextStyle(fontStyle: FontStyle.italic, color: Colors.grey))
              else
                for (final f in list)
                  Container(
                    margin: const EdgeInsets.only(bottom: 6),
                    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                    decoration: BoxDecoration(
                      color: const Color(0xFF1A1C20),
                      borderRadius: BorderRadius.circular(8),
                    ),
                    child: Row(
                      children: [
                        Expanded(child: Text(shortPath(f), style: const TextStyle(fontFamily: 'monospace'), overflow: TextOverflow.ellipsis)),
                        if (fileSize(f) != null)
                          Text(fileSize(f)!, style: const TextStyle(fontFamily: 'monospace', fontSize: 12, color: Colors.grey)),
                        IconButton(
                          icon: const Icon(Icons.close, size: 18),
                          tooltip: 'Remove',
                          onPressed: running
                              ? null
                              : () => setState(() {
                                    if (slot == 'updates') {
                                      updates.remove(f);
                                    } else {
                                      files.remove(f);
                                    }
                                  }),
                        ),
                      ],
                    ),
                  ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _runRow() {
    final ready = buildAction() != null;
    return Row(
      children: [
        FilledButton(
          onPressed: ready && !running ? _run : null,
          style: FilledButton.styleFrom(
            minimumSize: const Size(180, 42),
            shape: const StadiumBorder(),
          ),
          child: Text(runLabel(), style: const TextStyle(fontWeight: FontWeight.bold)),
        ),
        const SizedBox(width: 12),
        if (!ready)
          const Expanded(
            child: Text('Select the required files first',
                overflow: TextOverflow.ellipsis,
                style: TextStyle(color: Colors.grey, fontSize: 13)),
          )
        else if (running)
          const Expanded(
            child: Text('Working…',
                overflow: TextOverflow.ellipsis,
                style: TextStyle(color: Colors.grey, fontSize: 13)),
          ),
      ],
    );
  }

  Widget _usbBlock(List<String> paths) {
    return Column(
      children: [
        CheckboxListTile(controlAffinity: ListTileControlAffinity.leading,
          contentPadding: EdgeInsets.zero,
          dense: true,
          title: const Text('Direct split to USB'),
          value: usbOn,
          onChanged: running
              ? null
              : (v) => setState(() {
                    usbOn = v ?? false;
                    _remember();
                  }),
        ),
        if (usbOn)
          Row(
            children: [
              OutlinedButton(
                onPressed: running ? null : () => backend.send({'kind': 'info'}),
                child: const Text('Refresh'),
              ),
              const SizedBox(width: 8),
              Expanded(
                child: DropdownButtonFormField<String>(
                  value: usbItems()[usbSel.clamp(0, usbItems().length - 1)],
                  decoration: const InputDecoration(border: OutlineInputBorder(), isDense: true),
                  items: [for (final s in usbItems()) DropdownMenuItem(value: s, child: Text(s))],
                  onChanged: running
                      ? null
                      : (v) => setState(() {
                            usbSel = usbItems().indexOf(v ?? '');
                            _remember();
                          }),
                ),
              ),
              const SizedBox(width: 8),
              Expanded(
                child: DropdownButtonFormField<String>(
                  value: paths[pathSel.clamp(0, paths.length - 1)],
                  decoration: const InputDecoration(border: OutlineInputBorder(), isDense: true),
                  items: [for (final s in paths) DropdownMenuItem(value: s, child: Text(s))],
                  onChanged: running
                      ? null
                      : (v) => setState(() {
                            pathSel = paths.indexOf(v ?? '');
                            _remember();
                          }),
                ),
              ),
            ],
          ),
      ],
    );
  }

  Widget _console() {
    final cs = Theme.of(context).colorScheme;
    final total = log.length;
    final corte = total > 1000 ? total - 1000 : 0;
    final lines = corte == 0 ? log : log.sublist(corte);
    return Container(
      margin: const EdgeInsets.fromLTRB(0, 18, 16, 12),
      decoration: BoxDecoration(
        color: const Color(0xFF10131A),
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: cs.outlineVariant),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(14, 10, 6, 2),
            child: Row(
              children: [
                Text('SAÍDA',
                    style: TextStyle(
                        fontSize: 11,
                        letterSpacing: 1.4,
                        fontWeight: FontWeight.w700,
                        color: cs.onSurfaceVariant)),
                const Spacer(),
                if (log.isNotEmpty)
                  IconButton(
                    icon: const Icon(Icons.copy, size: 18),
                    tooltip: 'Copy output',
                    onPressed: () async {
                      await Clipboard.setData(ClipboardData(text: log.join('\n')));
                      if (mounted) {
                        ScaffoldMessenger.of(context).showSnackBar(
                            const SnackBar(content: Text('Output copied')));
                      }
                    },
                  ),
                if (log.isNotEmpty)
                  IconButton(
                    icon: const Icon(Icons.delete_outline, size: 18),
                    tooltip: 'Clear',
                    onPressed: () => setState(() => log = []),
                  ),
              ],
            ),
          ),
          Expanded(
            child: log.isEmpty
                ? const Center(
                    child: Text('Output will appear here…',
                        style: TextStyle(color: Colors.white38, fontSize: 12)))
                : SelectionArea(
                    child: ListView.builder(
                      controller: scrollCtrl,
                      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
                      itemCount: lines.length + (corte > 0 ? 1 : 0),
                      itemBuilder: (_, i) {
                        if (corte > 0 && i == 0) {
                          return Text('… $corte earlier lines',
                              style: const TextStyle(
                                  color: Color(0xFF8B949E),
                                  fontFamily: 'monospace',
                                  fontSize: 12,
                                  height: 1.45,
                                  fontStyle: FontStyle.italic));
                        }
                        final line = lines[i - (corte > 0 ? 1 : 0)];
                        final warn = line.contains('aborted') ||
                            line.contains('missing') ||
                            line.contains("couldn't find") ||
                            line.contains('Unknown feature');
                        return Text(line,
                            style: TextStyle(
                                fontFamily: 'monospace',
                                fontSize: 12,
                                height: 1.45,
                                color: warn ? cs.error : const Color(0xFFC9D1D9)));
                      },
                    ),
                  ),
          ),
        ],
      ),
    );
  }

  Widget _form() {
    final d = def;
    switch (d.kind) {
      case Kind.simple:
        return Column(children: [_filesCard('Input file', 'main'), const SizedBox(height: 10), _runRow()]);
      case Kind.split:
        final paths =
            d.flag ? ['SD root', r'switch\xci', r'sxos\xci'] : ['nsp', r'switch\nsp', r'sxos\nsp'];
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _filesCard('Input files', 'main'),
            const SizedBox(height: 10),
            _card(
              'Split options',
              Column(
                children: [
                  if (d.flag)
                    CheckboxListTile(controlAffinity: ListTileControlAffinity.leading,
                      contentPadding: EdgeInsets.zero,
                      dense: true,
                      title: const Text('Trim XCI empty space'),
                      value: trim,
                      onChanged: running
                          ? null
                          : (v) => setState(() {
                                trim = v ?? false;
                                _remember();
                              }),
                    ),
                  _usbBlock(paths),
                ],
              ),
            ),
            const SizedBox(height: 10),
            _runRow(),
          ],
        );
      case Kind.merge:
        return Column(children: [
          _filesCard(d.flag ? 'First part (.xc0 or .00)' : 'First part (00)', 'main'),
          const SizedBox(height: 10),
          _runRow(),
        ]);
      case Kind.update:
        return Column(children: [
          _filesCard(d.flag ? 'Base XCI' : 'Base NSP', 'main'),
          const SizedBox(height: 10),
          _filesCard('Update / DLC files', 'updates'),
          const SizedBox(height: 10),
          _runRow(),
        ]);
      case Kind.xciToNsp:
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _filesCard('Input XCI', 'main'),
            const SizedBox(height: 10),
            CheckboxListTile(controlAffinity: ListTileControlAffinity.leading,
              contentPadding: EdgeInsets.zero,
              dense: true,
              title: const Text('Split NSP file for FAT32'),
              value: splitChk,
              onChanged: running
                  ? null
                  : (v) => setState(() {
                        splitChk = v ?? false;
                        if (!splitChk) usbOn = false;
                        _remember();
                      }),
            ),
            if (splitChk) _usbBlock(['nsp', r'switch\nsp', r'sxos\nsp']),
            const SizedBox(height: 10),
            _runRow(),
          ],
        );
      case Kind.compress:
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _filesCard('Input files', 'main'),
            const SizedBox(height: 10),
            _card(
              'Compression level',
              SizedBox(
                width: 240,
                child: DropdownButtonFormField<String>(
                  value: levels[levelSel],
                  decoration: const InputDecoration(border: OutlineInputBorder(), isDense: true),
                  items: [for (final s in levels) DropdownMenuItem(value: s, child: Text(s))],
                  onChanged: running
                      ? null
                      : (v) => setState(() {
                            levelSel = levels.indexOf(v ?? 'AVERAGE');
                            _remember();
                          }),
                ),
              ),
            ),
            const SizedBox(height: 10),
            _runRow(),
          ],
        );
      case Kind.decompress:
      case Kind.extractFw:
      case Kind.extractSave:
        return Column(children: [
          _filesCard(
              d.kind == Kind.extractSave
                  ? 'Save files'
                  : 'Input files',
              'main'),
          const SizedBox(height: 10),
          _runRow(),
        ]);
      case Kind.fat32:
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _card(
              'Device',
              Row(
                children: [
                  OutlinedButton(
                    onPressed: running ? null : () => backend.send({'kind': 'info'}),
                    child: const Text('Refresh'),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: usb.isEmpty
                        ? const Text('(no devices)', style: TextStyle(color: Colors.grey))
                        : DropdownButtonFormField<String>(
                            value: usbItems()[fmtSel.clamp(0, usb.length - 1)],
                            decoration: const InputDecoration(border: OutlineInputBorder(), isDense: true),
                            items: [for (final s in usbItems()) DropdownMenuItem(value: s, child: Text(s))],
                            onChanged: running
                                ? null
                                : (v) => setState(() => fmtSel = usbItems().indexOf(v ?? '')),
                          ),
                  ),
                ],
              ),
            ),
            const SizedBox(height: 10),
            _runRow(),
          ],
        );
      case Kind.nro:
        return _nroForm();
    }
  }

  Widget _fieldRow(String label, Widget field) {
    return Padding(
      padding: const EdgeInsets.only(bottom: 10),
      child: Row(
        children: [
          SizedBox(width: 90, child: Text(label)),
          Expanded(child: field),
        ],
      ),
    );
  }

  Widget _textField(TextEditingController ctrl, {double width = 280}) {
    return SizedBox(
      width: width,
      child: TextField(
        controller: ctrl,
        onChanged: (_) => setState(() {}),
        decoration: const InputDecoration(border: OutlineInputBorder(), isDense: true),
      ),
    );
  }

  Widget _nroForm() {
    final titleidOk = validTitleId(titleIdCtrl.text);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _card(
          'Metadata',
          Column(
            children: [
              _fieldRow('App name', _textField(appNameCtrl)),
              _fieldRow('Author', _textField(authorCtrl)),
              _fieldRow('Version', _textField(versionCtrl)),
              _fieldRow(
                'Title ID',
                Row(
                  children: [
                    _textField(titleIdCtrl),
                    const SizedBox(width: 8),
                    OutlinedButton(
                      onPressed: running
                          ? null
                          : () => setState(() => titleIdCtrl.text = generateTitleId()),
                      child: const Text('Generate'),
                    ),
                  ],
                ),
              ),
              if (!titleidOk)
                Align(
                  alignment: Alignment.centerLeft,
                  child: Text('Title ID must be 16 hex digits (0-9, A-F)',
                      style: TextStyle(color: Theme.of(context).colorScheme.error, fontSize: 13)),
                ),
            ],
          ),
        ),
        const SizedBox(height: 10),
        _card(
          'Icon & options',
          Column(
            children: [
              Row(
                children: [
                  const SizedBox(width: 170, child: Text('Icon (256×256 JPG)')),
                  OutlinedButton(
                    onPressed: running
                        ? null
                        : () async {
                            final f = await FilePicker.pickFile(
                              type: FileType.custom,
                              allowedExtensions: const ['jpg', 'jpeg'],
                            );
                            final p = f?.path;
                            if (p != null) setState(() => icon = p);
                          },
                    child: const Text('Choose…'),
                  ),
                  const SizedBox(width: 8),
                  if (icon != null)
                    Expanded(
                      child: Text(shortPath(icon!),
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(fontFamily: 'monospace', color: Colors.grey)),
                    ),
                ],
              ),
              CheckboxListTile(controlAffinity: ListTileControlAffinity.leading,
                contentPadding: EdgeInsets.zero,
                dense: true,
                title: const Text('Allow screenshots'),
                value: shots,
                onChanged: running ? null : (v) => setState(() => shots = v ?? false),
              ),
              CheckboxListTile(controlAffinity: ListTileControlAffinity.leading,
                contentPadding: EdgeInsets.zero,
                dense: true,
                title: const Text('Allow video capture'),
                value: video,
                onChanged: running ? null : (v) => setState(() => video = v ?? false),
              ),
              CheckboxListTile(controlAffinity: ListTileControlAffinity.leading,
                contentPadding: EdgeInsets.zero,
                dense: true,
                title: const Text('No startup logo'),
                value: nologo,
                onChanged: running ? null : (v) => setState(() => nologo = v ?? false),
              ),
            ],
          ),
        ),
        const SizedBox(height: 10),
        _card(
          'Target',
          Column(
            children: [
              SegmentedButton<bool>(
                segments: const [
                  ButtonSegment(value: false, label: Text('Standard NRO')),
                  ButtonSegment(value: true, label: Text('RetroArch core')),
                ],
                selected: {if (core != null) core!},
                onSelectionChanged: running
                    ? null
                    : (s) => setState(() {
                          core = s.first;
                          nroPathCtrl.text =
                              core! ? '/retroarch/cores/core.nro' : '/switch/App-Dir/App.nro';
                        }),
              ),
              const SizedBox(height: 12),
              _fieldRow(core == true ? 'Core path' : 'NRO path', _textField(nroPathCtrl, width: 420)),
              if (core == true)
                _fieldRow('Roms path', _textField(romPathCtrl, width: 420)),
            ],
          ),
        ),
        const SizedBox(height: 10),
        _runRow(),
      ],
    );
  }
}
