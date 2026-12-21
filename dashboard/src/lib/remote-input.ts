export type RemoteDisplay = {
  index: number;
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
  online: boolean;
  scale: number;
  cursor_embedded: boolean;
};

export type MouseButton = "left" | "middle" | "right" | "back" | "forward";

export type KeyCommand = {
  type: "key";
  down: boolean;
  press: boolean;
  control_key?: string;
  unicode?: number;
  seq?: string;
  modifiers: string[];
};

const CONTROL_KEYS = new Map<string, string>([
  ["Alt", "Alt"],
  ["AltGraph", "AltGraph"],
  ["Backspace", "Backspace"],
  ["CapsLock", "CapsLock"],
  ["Control", "Control"],
  ["Delete", "Delete"],
  ["ArrowDown", "ArrowDown"],
  ["End", "End"],
  ["Escape", "Escape"],
  ["F1", "F1"],
  ["F2", "F2"],
  ["F3", "F3"],
  ["F4", "F4"],
  ["F5", "F5"],
  ["F6", "F6"],
  ["F7", "F7"],
  ["F8", "F8"],
  ["F9", "F9"],
  ["F10", "F10"],
  ["F11", "F11"],
  ["F12", "F12"],
  ["Home", "Home"],
  ["Insert", "Insert"],
  ["ArrowLeft", "ArrowLeft"],
  ["Meta", "Meta"],
  ["OS", "Meta"],
  ["PageDown", "PageDown"],
  ["PageUp", "PageUp"],
  ["Enter", "Enter"],
  ["ArrowRight", "ArrowRight"],
  ["Shift", "Shift"],
  [" ", "Space"],
  ["Tab", "Tab"],
  ["ArrowUp", "ArrowUp"],
  ["NumLock", "NumLock"],
  ["ScrollLock", "ScrollLock"],
  ["Pause", "Pause"],
  ["PrintScreen", "PrintScreen"],
  ["ContextMenu", "ContextMenu"],
]);

export function mapCanvasPointToRemote(
  clientX: number,
  clientY: number,
  rect: DOMRect,
  display: RemoteDisplay,
): { x: number; y: number } {
  const w = rect.width || 1;
  const h = rect.height || 1;
  const nx = Math.max(0, Math.min(1, (clientX - rect.left) / w));
  const ny = Math.max(0, Math.min(1, (clientY - rect.top) / h));
  const x = display.x + Math.round(nx * Math.max(0, display.width - 1));
  const y = display.y + Math.round(ny * Math.max(0, display.height - 1));
  return { x, y };
}

export function jsButtonToRustDesk(button: number): MouseButton {
  switch (button) {
    case 0:
      return "left";
    case 1:
      return "middle";
    case 2:
      return "right";
    case 3:
      return "back";
    case 4:
      return "forward";
    default:
      return "left";
  }
}

export function extractModifiers(
  e: Pick<MouseEvent, "ctrlKey" | "shiftKey" | "altKey" | "metaKey">,
): string[] {
  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Control");
  if (e.shiftKey) mods.push("Shift");
  if (e.altKey) mods.push("Alt");
  if (e.metaKey) mods.push("Meta");
  return mods;
}

export function mapKeyboardEventToCommand(
  e: KeyboardEvent,
  down: boolean,
): KeyCommand | null {
  if (e.key === "Dead" || e.key === "Process" || e.key === "Unidentified") {
    return null;
  }

  const modifiers = extractModifiers(e);

  if (e.code === "NumpadEnter") {
    return {
      type: "key",
      down,
      press: false,
      control_key: "NumpadEnter",
      modifiers,
    };
  }

  const mapped = CONTROL_KEYS.get(e.key);
  if (mapped) {
    return {
      type: "key",
      down,
      press: false,
      control_key: mapped,
      modifiers,
    };
  }

  // Printable character (supports ABNT2 accents, cedilla, symbols via Unicode)
  if (e.key.length === 1) {
    if (!down) return null;
    const codePoint = e.key.codePointAt(0);
    if (codePoint === undefined) return null;
    const isHotkeyCombo = e.ctrlKey || e.altKey || e.metaKey;
    return {
      type: "key",
      down: !isHotkeyCombo,
      press: isHotkeyCombo,
      unicode: codePoint,
      modifiers: isHotkeyCombo ? modifiers : [],
    };
  }

  return null;
}
