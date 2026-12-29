/**
 * Keyboard helpers for text typed with an input method (IME), such as
 * Japanese, Chinese or Cantonese keyboards.
 *
 * With an IME, Enter first confirms the word being composed. That key press
 * still reaches `onKeyDown` with `key === 'Enter'`, so a box that saves or
 * closes on Enter would close before the word lands. Escape likewise cancels
 * the composition, not the dialog.
 */

/** The parts of a keyboard event these helpers read. Both React and DOM events fit. */
export interface ImeKeyEvent {
  key: string;
  keyCode?: number;
  shiftKey?: boolean;
  nativeEvent?: { isComposing?: boolean };
  isComposing?: boolean;
}

/**
 * Chromium and WebView2 send keyCode 229 for key presses the IME handles.
 * Safari/WKWebView ends the composition just before the Enter keydown, so
 * `isComposing` is already false there and only 229 gives it away.
 */
const IME_PROCESS_KEY_CODE = 229;

/** True while the key press belongs to an IME composition. */
export function isImeComposing(e: ImeKeyEvent): boolean {
  return Boolean(
    e.nativeEvent?.isComposing || e.isComposing || e.keyCode === IME_PROCESS_KEY_CODE,
  );
}

/** Enter that should submit: not part of an IME composition. */
export function isSubmitEnter(e: ImeKeyEvent, { allowShift = true } = {}): boolean {
  if (e.key !== 'Enter' || isImeComposing(e)) return false;
  return allowShift || !e.shiftKey;
}

/** Escape that should cancel: not one that only cancels an IME composition. */
export function isCancelEscape(e: ImeKeyEvent): boolean {
  return e.key === 'Escape' && !isImeComposing(e);
}
