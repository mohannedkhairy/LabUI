// The subset of the local CM5 and show-hint APIs used in ManuscriptEditor.
declare module "codemirror" {
  type Position = { line: number; ch: number };
  export interface Editor {
    getValue(): string;
    getLine(line: number): string;
    getCursor(which?: "from" | "to"): Position;
    getTokenTypeAt(pos: Position): string | null;
    getSelection(): string;
    setSelection(from: Position, to: Position): void;
    somethingSelected(): boolean;
    setValue(value: string): void;
    setOption(key: string, value: unknown): void;
    replaceSelection(text: string, select?: string, origin?: string): void;
    replaceRange(text: string, from: Position, to: Position, origin: string): void;
    clearHistory(): void;
    refresh(): void;
    toggleComment(): void;
    focus(): void;
    hasFocus(): boolean;
    closeHint(): void;
    showHint(options: {
      hint(): { from: Position; to: Position; list: { text: string; displayText: string; hint(): void }[] };
      completeSingle: boolean; closeOnUnfocus: boolean; updateOnCursorActivity: boolean;
    }): void;
    on(name: "cursorActivity" | "blur", handler: () => void): void;
    on(name: "changes", handler: (cm: Editor, changes: { origin?: string }[]) => void): void;
  }
  export default function CodeMirror(container: HTMLElement, options: Record<string, unknown>): Editor;
}
declare module "codemirror/addon/*";
declare module "codemirror/mode/*";
