import React from 'react';
import { afterAll, expect, mock, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';

// The real select needs a browser; a plain stand-in exposes the same contract.
const originalSelect = { ...await import('../../src/components/ui/select') };
afterAll(() => { mock.module('../../src/components/ui/select', () => originalSelect); });
const Select = ({ children }: { value?: string; onValueChange?: (value: string) => void; children?: React.ReactNode }) => <div>{children}</div>;
const Pass = ({ children }: { children?: React.ReactNode }) => <>{children}</>;
mock.module('../../src/components/ui/select', () => ({
  Select, SelectContent: Pass, SelectItem: Pass, SelectTrigger: Pass, SelectValue: () => null,
}));

const { AudioSplitterOptions } = await import('../../src/components/AudioSplitterOptions');
type Choice = { mode: 'original' | 'hybrid'; spanSecs: number };

function render(value: Choice, provider: string | null, onChange = mock((_: Choice) => {})) {
  let renderer!: ReactTestRenderer;
  act(() => { renderer = create(<AudioSplitterOptions value={value} onChange={onChange} provider={provider} />); });
  return { renderer, onChange };
}
const textOf = (renderer: ReactTestRenderer) => JSON.stringify(renderer.toJSON());

test('the standard mode shows no time span field', () => {
  const { renderer } = render({ mode: 'original', spanSecs: 60 }, 'whisper');
  expect(renderer.root.findAllByType('input')).toHaveLength(0);
  expect(textOf(renderer)).toContain('silence of 2 seconds');
});

test('choosing smart pauses reports the new mode and keeps the span', () => {
  const { renderer, onChange } = render({ mode: 'original', spanSecs: 90 }, 'parakeet');
  act(() => { renderer.root.findByType(Select).props.onValueChange('hybrid'); });
  expect(onChange).toHaveBeenCalledWith({ mode: 'hybrid', spanSecs: 90 });
});

test('smart pauses show the span and explain a model limit only when it applies', () => {
  const whisper = render({ mode: 'hybrid', spanSecs: 60 }, 'whisper').renderer;
  expect(whisper.root.findByType('input').props.value).toBe('60');
  expect(textOf(whisper)).toContain('longer spans are shortened');

  const parakeet = render({ mode: 'hybrid', spanSecs: 60 }, 'parakeet').renderer;
  expect(textOf(parakeet)).not.toContain('longer spans are shortened');
});

test('a typed span is tidied and reported when focus leaves the field', () => {
  const { renderer, onChange } = render({ mode: 'hybrid', spanSecs: 60 }, 'parakeet');
  const input = () => renderer.root.findByType('input');

  act(() => { input().props.onChange({ target: { value: '5' } }); });
  expect(onChange).not.toHaveBeenCalled(); // still typing
  act(() => { input().props.onBlur(); });
  expect(onChange).toHaveBeenCalledWith({ mode: 'hybrid', spanSecs: 10 });
  expect(input().props.value).toBe('10');
});

test('an emptied span field goes back to the current value without reporting a change', () => {
  const { renderer, onChange } = render({ mode: 'hybrid', spanSecs: 90 }, 'parakeet');
  const input = () => renderer.root.findByType('input');

  for (const typed of ['', 'abc']) {
    act(() => { input().props.onChange({ target: { value: typed } }); });
    act(() => { input().props.onBlur(); });
    expect(onChange).not.toHaveBeenCalled();
    expect(input().props.value).toBe('90');
  }
});
