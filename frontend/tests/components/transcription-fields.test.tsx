import React from 'react';
import { afterAll, expect, mock, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';

// The real select needs a browser; a plain stand-in exposes the same contract.
const originalSelect = { ...await import('../../src/components/ui/select') };
afterAll(() => { mock.module('../../src/components/ui/select', () => originalSelect); });
const Select = ({ children }: { value?: string; onValueChange?: (value: string) => void; disabled?: boolean; children?: React.ReactNode }) => <div>{children}</div>;
const Pass = ({ children }: { children?: React.ReactNode }) => <>{children}</>;
const SelectItem = ({ children }: { value: string; children?: React.ReactNode }) => <span>{children}</span>;
mock.module('../../src/components/ui/select', () => ({
  Select, SelectContent: Pass, SelectItem, SelectTrigger: Pass, SelectValue: () => null,
}));

const { TranscriptionLanguageField } = await import('../../src/components/TranscriptionLanguageField');
const { GlossaryField } = await import('../../src/components/GlossaryField');

function render(element: React.ReactElement) {
  let renderer!: ReactTestRenderer;
  act(() => { renderer = create(element); });
  return renderer;
}
const textOf = (renderer: ReactTestRenderer) => JSON.stringify(renderer.toJSON());
const offered = (renderer: ReactTestRenderer) =>
  renderer.root.findAllByType(SelectItem).map((item) => item.props.value as string);

// ---- language ---------------------------------------------------------------

test('Qwen3-ASR offers Cantonese and Mandarin with the note for mixed meetings', () => {
  const renderer = render(<TranscriptionLanguageField provider="qwen-asr" value="auto" onChange={() => {}} />);
  expect(offered(renderer).slice(0, 4)).toEqual(['auto', 'zh', 'yue', 'en']);
  expect(offered(renderer)).not.toContain('auto-translate');
  expect(textOf(renderer)).toContain('Chinese (Mandarin)');
  expect(textOf(renderer)).toContain('Cantonese');
  expect(textOf(renderer)).toContain('Meeting mixes Chinese (Mandarin or Cantonese) with English?');
});

test('Whisper keeps its list, without Cantonese, and shows the help text of the dialog', () => {
  const renderer = render(
    <TranscriptionLanguageField provider="whisper" value="en" onChange={() => {}} helpText="Pick a language" />
  );
  expect(offered(renderer)).toContain('auto-translate');
  expect(offered(renderer)).not.toContain('yue');
  expect(renderer.root.findByType(Select).props.value).toBe('en');
  expect(textOf(renderer)).toContain('Pick a language');
  expect(textOf(renderer)).not.toContain('Meeting mixes');
});

test('Parakeet shows no list, only why', () => {
  const renderer = render(<TranscriptionLanguageField provider="parakeet" value="en" onChange={() => {}} />);
  expect(renderer.root.findAllByType(Select)).toHaveLength(0);
  expect(textOf(renderer)).toContain('supported for Parakeet');
});

test('a choice left over from another engine is shown as Auto Detect', () => {
  const renderer = render(<TranscriptionLanguageField provider="qwen-asr" value="auto-translate" onChange={() => {}} />);
  expect(renderer.root.findByType(Select).props.value).toBe('auto');
});

test('choosing a language reports its code', () => {
  const onChange = mock((_: string) => {});
  const renderer = render(<TranscriptionLanguageField provider="qwen-asr" value="auto" onChange={onChange} />);
  act(() => { renderer.root.findByType(Select).props.onValueChange('yue'); });
  expect(onChange).toHaveBeenCalledWith('yue');
});

// ---- glossary ---------------------------------------------------------------

test('the glossary box reports what is typed and counts the terms', () => {
  const onChange = mock((_: string) => {});
  const renderer = render(<GlossaryField value={'Acme, 陳大文'} onChange={onChange} provider="qwen-asr" />);
  const box = renderer.root.findByType('textarea');
  expect(box.props.value).toBe('Acme, 陳大文');
  expect(box.props.disabled).toBeFalsy();
  // React keeps the pieces of the sentence apart; the numbers and nouns are what matters.
  const text = textOf(renderer);
  expect(text).toContain('"2"," ","terms"');
  expect(text).toContain('"7"," of ","500"');
  expect(text).toContain('told to expect them');

  act(() => { box.props.onChange({ target: { value: 'Acme' } }); });
  expect(onChange).toHaveBeenCalledWith('Acme');
});

test('an empty glossary shows no count', () => {
  const renderer = render(<GlossaryField value="" onChange={() => {}} provider="whisper" />);
  expect(textOf(renderer)).not.toContain('characters');
  expect(textOf(renderer)).toContain('Whisper gets them as a hint');
});

test('Parakeet cannot use a glossary, so the box is off and says why', () => {
  const renderer = render(<GlossaryField value="Acme" onChange={() => {}} provider="parakeet" />);
  expect(renderer.root.findByType('textarea').props.disabled).toBe(true);
  expect(textOf(renderer)).toContain('Parakeet cannot use a glossary');
});

test('terms beyond the limit are announced as not used', () => {
  const long = Array.from({ length: 60 }, (_, i) => `一二三四五六七八九十${i}`).join('\n');
  const renderer = render(<GlossaryField value={long} onChange={() => {}} provider="qwen-asr" />);
  expect(textOf(renderer)).toContain('The glossary is full');
});

// ---- dialog body ------------------------------------------------------------

test('the dialog body scrolls instead of growing past the window, and can be narrower than its content', async () => {
  const { TranscriptionDialogBody } = await import('../../src/components/TranscriptionDialogBody');
  const renderer = render(
    <TranscriptionDialogBody>
      <p>options</p>
    </TranscriptionDialogBody>
  );
  const body = renderer.root.findByProps({ 'data-testid': 'transcription-dialog-body' });
  const classes = String(body.props.className).split(/\s+/);
  // Height limited by the window, with a scroll bar: the buttons below stay in view.
  expect(classes.some((name) => /^max-h-\[calc\(100vh-.+\)\]$/.test(name))).toBe(true);
  expect(classes).toContain('overflow-y-auto');
  // May shrink below the width of a long model name instead of widening the dialog.
  expect(classes).toContain('min-w-0');
  expect(textOf(renderer)).toContain('options');
});
