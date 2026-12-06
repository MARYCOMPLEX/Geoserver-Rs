import { useEffect, useRef } from 'react';
import * as monaco from 'monaco-editor';
import editorWorker from 'monaco-editor/esm/vs/editor/editor.worker?worker';
import jsonWorker from 'monaco-editor/esm/vs/language/json/json.worker?worker';
import htmlWorker from 'monaco-editor/esm/vs/language/html/html.worker?worker';
import type { StyleDiagnostic } from '@/api/types';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { cn } from '@/components/ui/utils';

/* -------------------------------------------------------------------------- */
/* Local Air-Gapped Monaco Worker Environment (ZERO CDN requests - OFF-02)    */
/* -------------------------------------------------------------------------- */

let monacoConfigured = false;

function ensureMonacoEnvironment(): void {
  if (monacoConfigured) return;
  monacoConfigured = true;

  const globalSelf = self as unknown as {
    MonacoEnvironment?: monaco.Environment;
  };

  globalSelf.MonacoEnvironment = {
    getWorker(_moduleId: string, label: string) {
      if (label === 'json') {
        return new jsonWorker();
      }
      if (label === 'html' || label === 'xml' || label === 'sld') {
        return new htmlWorker();
      }
      return new editorWorker();
    },
  };

  // Register CQL2 language highlighter & completions (UI-12)
  monaco.languages.register({ id: 'cql2' });
  monaco.languages.setMonarchTokensProvider('cql2', {
    ignoreCase: true,
    keywords: [
      'AND',
      'OR',
      'NOT',
      'IN',
      'BETWEEN',
      'LIKE',
      'ILIKE',
      'IS',
      'NULL',
      'TRUE',
      'FALSE',
      'CASE',
      'WHEN',
      'THEN',
      'ELSE',
      'END',
    ],
    spatialFunctions: [
      'S_INTERSECTS',
      'S_EQUALS',
      'S_DISJOINT',
      'S_TOUCHES',
      'S_WITHIN',
      'S_OVERLAPS',
      'S_CROSSES',
      'S_CONTAINS',
      'T_AFTER',
      'T_BEFORE',
      'T_CONTAINS',
      'T_DURING',
      'T_INTERSECTS',
      'BBOX',
      'DWITHIN',
      'BEYOND',
      'POINT',
      'LINESTRING',
      'POLYGON',
      'ENV',
    ],
    tokenizer: {
      root: [
        [/--.*$/, 'comment'],
        [/'([^'\\]|\\.)*'/, 'string'],
        [/"([^"\\]|\\.)*"/, 'variable'],
        [/\b\d+(\.\d+)?\b/, 'number'],
        [
          /[a-zA-Z_][\w]*/,
          {
            cases: {
              '@keywords': 'keyword',
              '@spatialFunctions': 'type.identifier',
              '@default': 'identifier',
            },
          },
        ],
        [/[=<>!]+/, 'operator'],
        [/[(),]/, 'delimiter'],
      ],
    },
  });

  monaco.languages.registerCompletionItemProvider('cql2', {
    provideCompletionItems(model, position) {
      const word = model.getWordUntilPosition(position);
      const range = {
        startLineNumber: position.lineNumber,
        endLineNumber: position.lineNumber,
        startColumn: word.startColumn,
        endColumn: word.endColumn,
      };
      const items = [
        'S_INTERSECTS(geom, BBOX(minx, miny, maxx, maxy))',
        'S_WITHIN(geom, POLYGON((...)))',
        'S_CONTAINS(geom, POINT(x y))',
        'T_DURING(timestamp, INTERVAL(...))',
        'AND',
        'OR',
        'NOT',
        'BETWEEN',
        'IN',
        'LIKE',
        'IS NOT NULL',
        'env("param", default)',
      ];
      return {
        suggestions: items.map((label) => ({
          label,
          kind: label.includes('(')
            ? monaco.languages.CompletionItemKind.Function
            : monaco.languages.CompletionItemKind.Keyword,
          insertText: label,
          range,
        })),
      };
    },
  });

  // Register custom Studio 2.0 dark/light themes synced with GeoServer-RS design tokens
  monaco.editor.defineTheme('geoserver-dark', {
    base: 'vs-dark',
    inherit: true,
    rules: [
      { token: 'keyword', foreground: '38BDF8', fontStyle: 'bold' },
      { token: 'tag', foreground: '38BDF8' },
      { token: 'attribute.name', foreground: '60A5FA' },
      { token: 'type.identifier', foreground: 'A78BFA' },
      { token: 'entity.name.function', foreground: 'A78BFA' },
      { token: 'predefined', foreground: 'A78BFA' },
      { token: 'string', foreground: '34D399' },
      { token: 'string.value.json', foreground: '34D399' },
      { token: 'string.key.json', foreground: '38BDF8' },
      { token: 'attribute.value', foreground: '34D399' },
      { token: 'number', foreground: 'FBBF24' },
      { token: 'comment', foreground: '64748B', fontStyle: 'italic' },
      { token: 'delimiter', foreground: '8B9BB2' },
    ],
    colors: {
      'editor.background': '#080C12',
      'editor.foreground': '#F1F5F9',
      'editor.lineHighlightBackground': '#0E141F',
      'editor.lineHighlightBorder': '#1B2537',
      'editor.selectionBackground': '#38BDF833',
      'editor.inactiveSelectionBackground': '#38BDF81C',
      'editorCursor.foreground': '#38BDF8',
      'editorLineNumber.foreground': '#64748B',
      'editorLineNumber.activeForeground': '#CBD5E1',
      'editorGutter.background': '#080C12',
      'editorIndentGuide.background1': '#1B2537',
      'editorIndentGuide.activeBackground1': '#26344B',
      'editorWidget.background': '#151E2E',
      'editorWidget.border': '#26344B',
      'editorSuggestWidget.background': '#151E2E',
      'editorSuggestWidget.border': '#26344B',
      'editorSuggestWidget.selectedBackground': '#223049',
      'editorHoverWidget.background': '#151E2E',
      'editorHoverWidget.border': '#26344B',
      'scrollbarSlider.background': '#3B4F6E66',
      'scrollbarSlider.hoverBackground': '#3B4F6E99',
      'scrollbarSlider.activeBackground': '#3B4F6ECC',
    },
  });

  monaco.editor.defineTheme('geoserver-light', {
    base: 'vs',
    inherit: true,
    rules: [
      { token: 'keyword', foreground: '0284C7', fontStyle: 'bold' },
      { token: 'tag', foreground: '0284C7' },
      { token: 'attribute.name', foreground: '2563EB' },
      { token: 'type.identifier', foreground: '7C3AED' },
      { token: 'entity.name.function', foreground: '7C3AED' },
      { token: 'predefined', foreground: '7C3AED' },
      { token: 'string', foreground: '059669' },
      { token: 'string.value.json', foreground: '059669' },
      { token: 'string.key.json', foreground: '0284C7' },
      { token: 'attribute.value', foreground: '059669' },
      { token: 'number', foreground: 'D97706' },
      { token: 'comment', foreground: '94A3B8', fontStyle: 'italic' },
      { token: 'delimiter', foreground: '64748B' },
    ],
    colors: {
      'editor.background': '#FFFFFF',
      'editor.foreground': '#0F172A',
      'editor.lineHighlightBackground': '#F1F5F9',
      'editor.lineHighlightBorder': '#E2E8F0',
      'editor.selectionBackground': '#0284C729',
      'editor.inactiveSelectionBackground': '#0284C717',
      'editorCursor.foreground': '#0284C7',
      'editorLineNumber.foreground': '#94A3B8',
      'editorLineNumber.activeForeground': '#334155',
      'editorGutter.background': '#FFFFFF',
      'editorIndentGuide.background1': '#E2E8F0',
      'editorIndentGuide.activeBackground1': '#CBD5E1',
      'editorWidget.background': '#FFFFFF',
      'editorWidget.border': '#CBD5E1',
      'editorSuggestWidget.background': '#FFFFFF',
      'editorSuggestWidget.border': '#CBD5E1',
      'editorSuggestWidget.selectedBackground': '#EEF2F7',
      'editorHoverWidget.background': '#FFFFFF',
      'editorHoverWidget.border': '#CBD5E1',
      'scrollbarSlider.background': '#94A3B866',
      'scrollbarSlider.hoverBackground': '#64748B88',
      'scrollbarSlider.activeBackground': '#64748BBB',
    },
  });
}

export type StudioEditorLanguage = 'json' | 'xml' | 'sql' | 'cql2' | 'yaml' | 'plaintext';

export interface MonacoCodeEditorProps {
  value: string;
  onChange?: (value: string) => void;
  language?: StudioEditorLanguage;
  readOnly?: boolean;
  height?: number | string;
  minimap?: boolean;
  wordWrap?: 'on' | 'off';
  diagnostics?: StyleDiagnostic[];
  onSaveShortcut?: (value: string) => void;
  className?: string;
}

export function MonacoCodeEditor({
  value,
  onChange,
  language = 'json',
  readOnly = false,
  height = '100%',
  minimap = false,
  wordWrap = 'on',
  diagnostics = [],
  onSaveShortcut,
  className,
}: MonacoCodeEditorProps) {
  const theme = useWorkbenchStore((s) => s.theme);
  const containerRef = useRef<HTMLDivElement>(null);
  const editorRef = useRef<monaco.editor.IStandaloneCodeEditor | null>(null);
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  const onSaveRef = useRef(onSaveShortcut);
  onSaveRef.current = onSaveShortcut;

  useEffect(() => {
    ensureMonacoEnvironment();
    if (!containerRef.current) return;

    const editor = monaco.editor.create(containerRef.current, {
      value,
      language,
      readOnly,
      theme: theme === 'dark' ? 'geoserver-dark' : 'geoserver-light',
      automaticLayout: true,
      minimap: { enabled: minimap },
      wordWrap,
      fontSize: 13.5,
      lineHeight: 22,
      fontFamily: '"JetBrains Mono Variable", "SF Mono", "JetBrains Mono", "Cascadia Code", ui-monospace, Menlo, Consolas, monospace',
      fontLigatures: true,
      tabSize: 2,
      scrollBeyondLastLine: false,
      renderLineHighlight: 'all',
      smoothScrolling: true,
      padding: { top: 10, bottom: 10 },
    });

    const sub = editor.onDidChangeModelContent(() => {
      onChangeRef.current?.(editor.getValue());
    });

    editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => {
      onSaveRef.current?.(editor.getValue());
    });

    editorRef.current = editor;

    return () => {
      sub.dispose();
      editor.dispose();
      editorRef.current = null;
    };
    // Only instantiate once per mount
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Sync external value updates without losing cursor when equal
  useEffect(() => {
    const editor = editorRef.current;
    if (!editor) return;
    if (editor.getValue() !== value) {
      editor.setValue(value);
    }
  }, [value]);

  // Sync language
  useEffect(() => {
    const editor = editorRef.current;
    const model = editor?.getModel();
    if (model) {
      monaco.editor.setModelLanguage(model, language);
    }
  }, [language]);

  // Sync theme seamlessly across editor surface & syntax tokens
  useEffect(() => {
    ensureMonacoEnvironment();
    monaco.editor.setTheme(theme === 'dark' ? 'geoserver-dark' : 'geoserver-light');
  }, [theme]);

  // Sync readOnly / wordWrap / minimap
  useEffect(() => {
    editorRef.current?.updateOptions({
      readOnly,
      wordWrap,
      minimap: { enabled: minimap },
    });
  }, [readOnly, wordWrap, minimap]);

  // Sync StyleDiagnostic markers (line/column errors & warnings from gs-style)
  useEffect(() => {
    const model = editorRef.current?.getModel();
    if (!model) return;
    const markers: monaco.editor.IMarkerData[] = diagnostics.map((d) => ({
      severity:
        d.severity === 'error'
          ? monaco.MarkerSeverity.Error
          : d.severity === 'warning'
            ? monaco.MarkerSeverity.Warning
            : monaco.MarkerSeverity.Info,
      message: d.message,
      startLineNumber: Math.max(1, d.line ?? 1),
      startColumn: Math.max(1, d.column ?? 1),
      endLineNumber: Math.max(1, d.end_line ?? d.line ?? 1),
      endColumn: Math.max(2, d.end_column ?? (d.column ? d.column + 10 : 80)),
      code: d.code,
    }));
    monaco.editor.setModelMarkers(model, 'geoserver-rs', markers);
  }, [diagnostics]);

  return (
    <div
      ref={containerRef}
      data-theme={theme}
      style={{ height }}
      className={cn(
        'w-full overflow-hidden rounded-lg border border-border-default bg-bg-surface dark:bg-bg-canvas transition-colors',
        className,
      )}
    />
  );
}
