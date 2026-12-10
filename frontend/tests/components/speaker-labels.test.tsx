import React from 'react';
import { expect, test } from 'bun:test';
import { act, create, type ReactTestRenderer } from 'react-test-renderer';
import { SpeakerLabelsField } from '../../src/components/SpeakerLabelsField';
import { Switch } from '../../src/components/ui/switch';

function render(element: React.ReactElement) {
  let renderer!: ReactTestRenderer;
  act(() => { renderer = create(element); });
  return renderer;
}

test('the switch shows its state and explains renaming', () => {
  const renderer = render(<SpeakerLabelsField checked={true} onChange={() => {}} />);
  expect(renderer.root.findByType(Switch).props.checked).toBe(true);
  const text = JSON.stringify(renderer.toJSON());
  expect(text).toContain('Label speakers');
  expect(text).toContain('rename them afterwards');
});

test('switching reports the new state', () => {
  const seen: boolean[] = [];
  const renderer = render(<SpeakerLabelsField checked={false} onChange={(v) => seen.push(v)} />);
  act(() => renderer.root.findByType(Switch).props.onCheckedChange(true));
  expect(seen).toEqual([true]);
});

test('with Standard splitting the note says Smart pauses is used instead', () => {
  const on = JSON.stringify(render(<SpeakerLabelsField checked={true} onChange={() => {}} standardSplitting />).toJSON());
  expect(on).toContain('using Smart pauses splitting instead of Standard');
  const off = JSON.stringify(render(<SpeakerLabelsField checked={false} onChange={() => {}} standardSplitting />).toJSON());
  expect(off).not.toContain('Smart pauses');
  const smart = JSON.stringify(render(<SpeakerLabelsField checked={true} onChange={() => {}} standardSplitting={false} />).toJSON());
  expect(smart).not.toContain('Smart pauses');
});
