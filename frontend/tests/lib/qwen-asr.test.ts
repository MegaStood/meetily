import { describe, expect, test } from 'bun:test';
import {
  QWEN_ASR_PROVIDER,
  describeDownload,
  downloadPercent,
  formatModelSize,
  isModelReady,
  modelDisplayName,
  modelPhase,
} from '../../src/lib/qwen-asr';

describe('Qwen3-ASR model state', () => {
  test('the provider name matches the native side', () => {
    // PROVIDER in frontend/src-tauri/src/qwen_asr_engine/mod.rs.
    expect(QWEN_ASR_PROVIDER).toBe('qwen-asr');
  });

  test('every status of the native side has a phase', () => {
    expect(modelPhase('Available')).toBe('ready');
    expect(modelPhase('Missing')).toBe('missing');
    expect(modelPhase({ Downloading: { progress: 40 } })).toBe('downloading');
    expect(modelPhase({ Corrupted: { file_size: 2, expected_min_size: 4 } })).toBe('damaged');
    expect(modelPhase({ Error: 'disk full' })).toBe('error');
  });

  test('only an available model is ready', () => {
    expect(isModelReady('Available')).toBeTrue();
    expect(isModelReady('Missing')).toBeFalse();
    expect(isModelReady({ Downloading: { progress: 99 } })).toBeFalse();
  });

  test('the percent of a running download is a whole number from 0 to 100', () => {
    expect(downloadPercent({ Downloading: { progress: 40 } })).toBe(40);
    expect(downloadPercent({ Downloading: { progress: 140 } })).toBe(100);
    expect(downloadPercent({ Downloading: { progress: -3 } })).toBe(0);
    expect(downloadPercent('Missing')).toBeNull();
    expect(downloadPercent('Available')).toBeNull();
  });
});

describe('texts for the model card', () => {
  test('sizes read as GB from 1024 MB on', () => {
    expect(formatModelSize(2403)).toBe('2.3 GB');
    expect(formatModelSize(670)).toBe('670 MB');
    expect(formatModelSize(1024)).toBe('1.0 GB');
    expect(formatModelSize(0)).toBe('');
    expect(formatModelSize(Number.NaN)).toBe('');
  });

  test('the catalog name becomes a readable name', () => {
    expect(modelDisplayName('qwen3-asr-1.7b-q8')).toBe('Qwen3-ASR 1.7B');
    expect(modelDisplayName('something-else')).toBe('something-else');
  });

  test('a running download is described with amount and speed', () => {
    expect(describeDownload({ downloaded_mb: 812.4, total_mb: 2403.9, speed_mbps: 24.52 })).toBe(
      '812 MB of 2.3 GB, 24.5 MB/s'
    );
    expect(describeDownload({ downloaded_mb: 0, total_mb: 2403.9, speed_mbps: 0 })).toBe('0 MB of 2.3 GB');
    expect(describeDownload({})).toBe('');
  });
});
