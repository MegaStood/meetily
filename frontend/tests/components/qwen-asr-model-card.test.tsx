import React from 'react';
import { expect, mock, test } from 'bun:test';
import { act, create, type ReactTestInstance, type ReactTestRenderer } from 'react-test-renderer';
import { QwenAsrModelCardView, type QwenAsrModelCardViewProps } from '../../src/components/QwenAsrModelCard';
import type { QwenAsrModelInfo, QwenAsrModelStatus } from '../../src/lib/qwen-asr';

const model = (status: QwenAsrModelStatus): QwenAsrModelInfo => ({
  name: 'qwen3-asr-1.7b-q8',
  path: '/models/qwen-asr/qwen3-asr-1.7b-q8',
  size_mb: 2403,
  status,
  description: 'Qwen3-ASR 1.7B. 30 languages.',
});

/** The words inside a rendered element, without its icons. */
function wordsIn(instance: ReactTestInstance): string {
  return instance.children
    .map((child) => (typeof child === 'string' ? child : wordsIn(child)))
    .join('');
}

function render(props: Partial<QwenAsrModelCardViewProps>) {
  const actions = { onDownload: mock(() => {}), onCancel: mock(() => {}), onDelete: mock(() => {}) };
  let renderer!: ReactTestRenderer;
  act(() => {
    renderer = create(
      <QwenAsrModelCardView model={model('Missing')} progress={null} error={null} {...actions} {...props} />
    );
  });
  const text = JSON.stringify(renderer.toJSON());
  const button = (label: string) =>
    renderer.root.findAllByType('button').find((b) => wordsIn(b).includes(label));
  return { renderer, text, button, actions };
}

test('a model that is not on the computer offers its download with the size', () => {
  const { text, button, actions } = render({ model: model('Missing') });
  expect(text).toContain('Qwen3-ASR 1.7B');
  expect(text).toContain('2.3 GB');
  expect(text).toContain('continues where it stopped');
  act(() => { button('Download')!.props.onClick(); });
  expect(actions.onDownload).toHaveBeenCalledTimes(1);
  expect(button('Cancel')).toBeUndefined();
});

test('a running download shows its progress and can be cancelled', () => {
  const { text, button, actions } = render({
    model: model({ Downloading: { progress: 10 } }),
    progress: { modelName: 'qwen3-asr-1.7b-q8', progress: 34, downloaded_mb: 812.4, total_mb: 2403.9, speed_mbps: 24.5, status: 'downloading' },
  });
  expect(text).toContain('34');
  expect(text).toContain('812 MB of 2.3 GB, 24.5 MB/s');
  expect(text).toContain('"width":"34%"');
  expect(button('Download')).toBeUndefined();
  act(() => { button('Cancel')!.props.onClick(); });
  expect(actions.onCancel).toHaveBeenCalledTimes(1);
});

test('a download started elsewhere is shown from the model status alone', () => {
  const { text, button } = render({ model: model({ Downloading: { progress: 61 } }) });
  expect(text).toContain('"width":"61%"');
  expect(button('Cancel')).toBeDefined();
});

test('a downloaded model says so; deleting is offered only where asked for', () => {
  const inDialog = render({ model: model('Available') });
  expect(inDialog.text).toContain('Downloaded');
  expect(inDialog.button('Download')).toBeUndefined();
  expect(inDialog.button('Delete')).toBeUndefined();

  const inSettings = render({ model: model('Available'), allowDelete: true });
  act(() => { inSettings.button('Delete')!.props.onClick(); });
  expect(inSettings.actions.onDelete).toHaveBeenCalledTimes(1);
});

test('damaged files ask for a new download', () => {
  const { text, button } = render({ model: model({ Corrupted: { file_size: 2, expected_min_size: 4 } }) });
  expect(text).toContain('incomplete');
  expect(button('Download')).toBeDefined();
});

test('a failure is shown next to the way to try again', () => {
  const { text, button } = render({ model: model('Missing'), error: 'the server answered 503 for model.gguf' });
  expect(text).toContain('the server answered 503');
  expect(button('Download')).toBeDefined();
});

test('nothing is shown while the model is unknown, except a failure', () => {
  expect(render({ model: null }).renderer.toJSON()).toBeNull();
  expect(render({ model: null, error: 'not initialized' }).text).toContain('not initialized');
});
