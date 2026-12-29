import { describe, expect, test } from 'bun:test';
import { isCancelEscape, isImeComposing, isSubmitEnter } from '../../src/lib/ime';

// Key presses as browsers report them while a Japanese/Chinese IME is active.
const composingEnterChromium = { key: 'Enter', keyCode: 229, nativeEvent: { isComposing: true } };
const composingEnterWebKit = { key: 'Enter', keyCode: 229, nativeEvent: { isComposing: false } };
const composingEnterFlagOnly = { key: 'Enter', keyCode: 13, nativeEvent: { isComposing: true } };
const plainEnter = { key: 'Enter', keyCode: 13, nativeEvent: { isComposing: false } };

describe('IME composition', () => {
  test('is detected from isComposing or keyCode 229', () => {
    expect(isImeComposing(composingEnterChromium)).toBe(true);
    expect(isImeComposing(composingEnterWebKit)).toBe(true);
    expect(isImeComposing(composingEnterFlagOnly)).toBe(true);
    expect(isImeComposing({ key: 'Enter', isComposing: true })).toBe(true);
    expect(isImeComposing(plainEnter)).toBe(false);
    expect(isImeComposing({ key: 'a' })).toBe(false);
  });
});

describe('Enter that submits', () => {
  test('confirming an IME word does not submit', () => {
    expect(isSubmitEnter(composingEnterChromium)).toBe(false);
    expect(isSubmitEnter(composingEnterWebKit)).toBe(false);
    expect(isSubmitEnter(composingEnterFlagOnly)).toBe(false);
  });

  test('a plain Enter submits, other keys do not', () => {
    expect(isSubmitEnter(plainEnter)).toBe(true);
    expect(isSubmitEnter({ key: 'a', keyCode: 65 })).toBe(false);
  });

  test('Shift+Enter submits unless the box keeps it for a new line', () => {
    const shiftEnter = { ...plainEnter, shiftKey: true };
    expect(isSubmitEnter(shiftEnter)).toBe(true);
    expect(isSubmitEnter(shiftEnter, { allowShift: false })).toBe(false);
    expect(isSubmitEnter(plainEnter, { allowShift: false })).toBe(true);
  });
});

describe('Escape that cancels', () => {
  test('only outside an IME composition', () => {
    expect(isCancelEscape({ key: 'Escape', keyCode: 27 })).toBe(true);
    expect(isCancelEscape({ key: 'Escape', keyCode: 229, nativeEvent: { isComposing: true } })).toBe(false);
    expect(isCancelEscape(plainEnter)).toBe(false);
  });
});
