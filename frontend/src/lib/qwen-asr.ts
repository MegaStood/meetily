/**
 * Qwen3-ASR: the speech engine for imported files and re-transcription that
 * handles Cantonese, Mandarin and English in one meeting.
 *
 * Types and calls for its models. The model is not part of the installer; it
 * is downloaded once, on first use.
 */
import { invoke } from '@tauri-apps/api/core';

/** The `provider` value the import and re-transcription commands expect. */
export const QWEN_ASR_PROVIDER = 'qwen-asr';

export const QWEN_ASR_DOWNLOAD_PROGRESS_EVENT = 'qwen-asr-model-download-progress';
export const QWEN_ASR_DOWNLOAD_COMPLETE_EVENT = 'qwen-asr-model-download-complete';
export const QWEN_ASR_DOWNLOAD_ERROR_EVENT = 'qwen-asr-model-download-error';

/** Same shape as the status of the other engines' models. */
export type QwenAsrModelStatus =
  | 'Available'
  | 'Missing'
  | { Downloading: { progress: number } }
  | { Error: string }
  | { Corrupted: { file_size: number; expected_min_size: number } };

export interface QwenAsrModelInfo {
  name: string;
  path: string;
  size_mb: number;
  status: QwenAsrModelStatus;
  description: string;
}

export interface QwenAsrDownloadProgressEvent {
  modelName: string;
  /** Whole percent, 0 to 100. */
  progress: number;
  downloaded_mb?: number;
  total_mb?: number;
  speed_mbps?: number;
  status: 'downloading' | 'completed' | 'cancelled';
}

export interface QwenAsrDownloadErrorEvent {
  modelName: string;
  error: string;
}

/** What a model card shows and offers. */
export type QwenAsrModelPhase = 'ready' | 'downloading' | 'missing' | 'damaged' | 'error';

export function modelPhase(status: QwenAsrModelStatus): QwenAsrModelPhase {
  if (status === 'Available') return 'ready';
  if (status === 'Missing') return 'missing';
  if ('Downloading' in status) return 'downloading';
  if ('Corrupted' in status) return 'damaged';
  return 'error';
}

export function isModelReady(status: QwenAsrModelStatus): boolean {
  return modelPhase(status) === 'ready';
}

/** Percent of a running download, otherwise `null`. */
export function downloadPercent(status: QwenAsrModelStatus): number | null {
  if (typeof status === 'object' && 'Downloading' in status) {
    return Math.max(0, Math.min(100, Math.round(status.Downloading.progress)));
  }
  return null;
}

/** `2403` -> `2.3 GB`, `670` -> `670 MB`. */
export function formatModelSize(sizeMb: number): string {
  if (!Number.isFinite(sizeMb) || sizeMb <= 0) return '';
  return sizeMb >= 1024 ? `${(sizeMb / 1024).toFixed(1)} GB` : `${Math.round(sizeMb)} MB`;
}

/** `qwen3-asr-1.7b-q8` -> `Qwen3-ASR 1.7B`. */
export function modelDisplayName(name: string): string {
  const match = /^qwen3-asr-([0-9.]+b)/i.exec(name);
  return match ? `Qwen3-ASR ${match[1].toUpperCase()}` : name;
}

/** One line under a progress bar: `812 MB of 2.3 GB, 24.5 MB/s`. */
export function describeDownload(event: Pick<QwenAsrDownloadProgressEvent, 'downloaded_mb' | 'total_mb' | 'speed_mbps'>): string {
  const parts: string[] = [];
  if (typeof event.downloaded_mb === 'number' && typeof event.total_mb === 'number') {
    parts.push(`${formatModelSize(event.downloaded_mb) || '0 MB'} of ${formatModelSize(event.total_mb)}`);
  }
  if (typeof event.speed_mbps === 'number' && event.speed_mbps > 0) {
    parts.push(`${event.speed_mbps.toFixed(1)} MB/s`);
  }
  return parts.join(', ');
}

export const QwenAsrAPI = {
  getModels: () => invoke<QwenAsrModelInfo[]>('qwen_asr_get_available_models'),
  /** Resolves when the download ended: finished, cancelled, or rejected with the reason it failed. */
  downloadModel: (modelName: string) => invoke<void>('qwen_asr_download_model', { modelName }),
  cancelDownload: (modelName: string) => invoke<void>('qwen_asr_cancel_download', { modelName }),
  deleteModel: (modelName: string) => invoke<void>('qwen_asr_delete_model', { modelName }),
};
