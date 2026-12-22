// Physical keys to PC scan codes (set 1). Sending positions rather than letters lets the
// remote machine apply its own keyboard layout.
const plain: Record<string, number> = {
  Escape: 0x01, Minus: 0x0c, Equal: 0x0d, Backspace: 0x0e, Tab: 0x0f, BracketLeft: 0x1a, BracketRight: 0x1b, Enter: 0x1c, ControlLeft: 0x1d,
  Semicolon: 0x27, Quote: 0x28, Backquote: 0x29, ShiftLeft: 0x2a, Backslash: 0x2b, Comma: 0x33, Period: 0x34, Slash: 0x35, ShiftRight: 0x36,
  NumpadMultiply: 0x37, AltLeft: 0x38, Space: 0x39, CapsLock: 0x3a, NumLock: 0x45, ScrollLock: 0x46, Numpad7: 0x47, Numpad8: 0x48, Numpad9: 0x49,
  NumpadSubtract: 0x4a, Numpad4: 0x4b, Numpad5: 0x4c, Numpad6: 0x4d, NumpadAdd: 0x4e, Numpad1: 0x4f, Numpad2: 0x50, Numpad3: 0x51, Numpad0: 0x52,
  NumpadDecimal: 0x53, IntlBackslash: 0x56, F11: 0x57, F12: 0x58,
};
"1234567890".split("").forEach((c, i) => (plain[`Digit${c}`] = 0x02 + i));
[["QWERTYUIOP", 0x10], ["ASDFGHJKL", 0x1e], ["ZXCVBNM", 0x2c]].forEach(([row, base]) => [...(row as string)].forEach((c, i) => (plain[`Key${c}`] = (base as number) + i)));
for (let i = 1; i <= 10; i++) plain[`F${i}`] = 0x3a + i;

const extended: Record<string, number> = {
  NumpadEnter: 0x1c, ControlRight: 0x1d, NumpadDivide: 0x35, AltRight: 0x38, Home: 0x47, ArrowUp: 0x48, PageUp: 0x49, ArrowLeft: 0x4b, ArrowRight: 0x4d,
  End: 0x4f, ArrowDown: 0x50, PageDown: 0x51, Insert: 0x52, Delete: 0x53, MetaLeft: 0x5b, MetaRight: 0x5c, ContextMenu: 0x5d,
};

export function key(code: string, down: boolean) {
  const ext = code in extended;
  const scan = ext ? extended[code] : plain[code];
  return scan === undefined ? null : { t: "key", scan, ext, down };
}

export const combo = (...codes: string[]) => [...codes.map((c) => key(c, true)!), ...codes.reverse().map((c) => key(c, false)!)];
