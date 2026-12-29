import React from 'react';
import { expect, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';
import { EditableTitle } from '../../src/components/EditableTitle';

function renderEditing(onFinishEditing: () => void) {
  let renderer!: ReactTestRenderer;
  act(() => {
    renderer = create(
      <EditableTitle
        title="会議"
        isEditing
        onStartEditing={() => {}}
        onFinishEditing={onFinishEditing}
        onChange={() => {}}
      />,
      { createNodeMock: () => ({ style: {}, scrollHeight: 40 }) },
    );
  });
  return renderer;
}

function pressKey(renderer: ReactTestRenderer, event: Record<string, unknown>) {
  let prevented = false;
  const keyEvent = { shiftKey: false, preventDefault: () => { prevented = true; }, ...event };
  act(() => renderer.root.findByType('textarea').props.onKeyDown(keyEvent));
  return prevented;
}

test('Enter that confirms an IME word keeps the title box open', () => {
  let finished = 0;
  const renderer = renderEditing(() => { finished += 1; });
  const prevented = pressKey(renderer, { key: 'Enter', keyCode: 229, nativeEvent: { isComposing: true } });
  expect(finished).toBe(0);
  expect(prevented).toBe(false);
});

test('a plain Enter closes the title box', () => {
  let finished = 0;
  const renderer = renderEditing(() => { finished += 1; });
  expect(pressKey(renderer, { key: 'Enter', keyCode: 13, nativeEvent: { isComposing: false } })).toBe(true);
  expect(finished).toBe(1);
});

test('Shift+Enter still adds a line instead of closing', () => {
  let finished = 0;
  const renderer = renderEditing(() => { finished += 1; });
  pressKey(renderer, { key: 'Enter', keyCode: 13, shiftKey: true, nativeEvent: { isComposing: false } });
  expect(finished).toBe(0);
});
