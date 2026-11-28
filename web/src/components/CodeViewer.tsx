import Editor, { loader, type OnMount } from "@monaco-editor/react";
import * as monaco from "monaco-editor";
import EditorWorker from "monaco-editor/esm/vs/editor/editor.worker?worker";
import { useEffect, useRef } from "react";
import { useTheme } from "@/hooks/useTheme";
import { monacoLanguage } from "@/lib/languages";

// Bundle Monaco locally (no CDN). Read-only viewing only needs the base worker.
(self as unknown as { MonacoEnvironment: monaco.Environment }).MonacoEnvironment = {
  getWorker: () => new EditorWorker(),
};
loader.config({ monaco });

export interface CodeViewerProps {
  path: string;
  content: string;
  language?: string;
  /** 1-based line to reveal and highlight. */
  line?: number | null;
  height?: string | number;
}

/** Read-only Monaco source viewer. Default export so it can be React.lazy'd. */
export default function CodeViewer({ path, content, language, line, height = "100%" }: CodeViewerProps) {
  const { resolved } = useTheme();
  const editorRef = useRef<monaco.editor.IStandaloneCodeEditor | null>(null);
  const decoRef = useRef<monaco.editor.IEditorDecorationsCollection | null>(null);

  const reveal = () => {
    const ed = editorRef.current;
    if (!ed || !line) return;
    ed.revealLineInCenter(line);
    decoRef.current?.clear();
    decoRef.current = ed.createDecorationsCollection([
      { range: new monaco.Range(line, 1, line, 1), options: { isWholeLine: true, className: "mantis-line-hl" } },
    ]);
  };

  const onMount: OnMount = (ed) => {
    editorRef.current = ed;
    reveal();
  };
  useEffect(reveal, [line, content]);

  return (
    <Editor
      height={height}
      path={path}
      value={content}
      language={monacoLanguage(language, path)}
      theme={resolved === "dark" ? "vs-dark" : "vs"}
      onMount={onMount}
      options={{
        readOnly: true,
        domReadOnly: true,
        minimap: { enabled: false },
        fontFamily: "JetBrains Mono, ui-monospace, monospace",
        fontSize: 12.5,
        lineHeight: 19,
        scrollBeyondLastLine: false,
        renderLineHighlight: "none",
        automaticLayout: true,
        contextmenu: false,
        stickyScroll: { enabled: true },
        padding: { top: 8 },
      }}
    />
  );
}
