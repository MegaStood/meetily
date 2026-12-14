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

const noCard = {
  accurateAvailable: false,
  accurateNote: 'Needs a graphics chip: an Nvidia RTX card, or any DirectX 12 chip on Windows',
  gpu: { state: 'noCard' as const },
};
const rtx = {
  accurateAvailable: true,
  accurateNote: 'Uses your NVIDIA GeForce RTX 5080',
  gpu: { state: 'ready' as const, name: 'NVIDIA GeForce RTX 5080', capability: '12.0', memoryMb: 16384 },
};

function radios(renderer: ReactTestRenderer) {
  return renderer.root.findAll((node) => node.type === 'input' && node.props.type === 'radio');
}

test('without a card Accurate is greyed out with the reason', () => {
  const renderer = render(
    <SpeakerLabelsField checked={true} onChange={() => {}} engine="fast" onEngineChange={() => {}} engines={noCard} />,
  );
  const [fast, accurate] = radios(renderer);
  expect(fast.props.checked).toBe(true);
  expect(fast.props.disabled).toBe(false);
  expect(accurate.props.disabled).toBe(true);
  expect(JSON.stringify(renderer.toJSON())).toContain('Needs a graphics chip');
});

test('with a card Accurate can be picked and names the card', () => {
  const picked: string[] = [];
  const renderer = render(
    <SpeakerLabelsField checked={true} onChange={() => {}} engine="fast" onEngineChange={(e) => picked.push(e)} engines={rtx} />,
  );
  const accurate = radios(renderer)[1];
  expect(accurate.props.disabled).toBe(false);
  act(() => accurate.props.onChange());
  expect(picked).toEqual(['accurate']);
  expect(JSON.stringify(renderer.toJSON())).toContain('Uses your NVIDIA GeForce RTX 5080');
});

test('the engine choice is hidden while labels are off, and waits for the check', () => {
  const off = render(<SpeakerLabelsField checked={false} onChange={() => {}} engine="fast" onEngineChange={() => {}} engines={rtx} />);
  expect(radios(off)).toHaveLength(0);
  const checking = render(<SpeakerLabelsField checked={true} onChange={() => {}} engine="fast" onEngineChange={() => {}} engines={null} />);
  expect(radios(checking)[1].props.disabled).toBe(true);
  expect(JSON.stringify(checking.toJSON())).toContain('Checking for a graphics chip');
});
