/**
 * The models a file import or re-transcription can use, and which one a
 * dialog selects when it opens.
 *
 * Pure helpers; the hook `useTranscriptionModels` does the fetching.
 */
import {
  QWEN_ASR_PROVIDER,
  QwenAsrModelInfo,
  isModelReady,
  modelDisplayName,
} from '@/lib/qwen-asr';

export type BatchProvider = 'whisper' | 'parakeet' | typeof QWEN_ASR_PROVIDER;

export interface ModelOption {
  provider: BatchProvider;
  name: string;
  displayName: string;
  size_mb: number;
  /** Listed although it is not on this computer yet; it has to be downloaded before use. */
  needsDownload?: boolean;
}

export interface ConfiguredModel {
  provider?: string;
  model?: string;
}

export const LAST_BATCH_MODEL_KEY = 'batchTranscriptionModel';

export function modelKey(model: Pick<ModelOption, 'provider' | 'name'>): string {
  return `${model.provider}:${model.name}`;
}

export function findModel(models: ModelOption[], key: string | null | undefined): ModelOption | undefined {
  if (!key) return undefined;
  return models.find((model) => modelKey(model) === key);
}

/**
 * Qwen3-ASR models are listed whether or not they are downloaded, so that the
 * person can find the engine and fetch its model from the dialog.
 */
export function qwenAsrModelOptions(models: QwenAsrModelInfo[]): ModelOption[] {
  return models.map((model) => ({
    provider: QWEN_ASR_PROVIDER,
    name: model.name,
    displayName: `🌏 ${modelDisplayName(model.name)}`,
    size_mb: model.size_mb,
    needsDownload: !isModelReady(model.status),
  }));
}

/**
 * The model a dialog starts with:
 * the one used for the last import or re-transcription, else the model of the
 * app's transcription setting, else the first one that is ready to use.
 */
export function pickDefaultModelKey(
  models: ModelOption[],
  configured: ConfiguredModel | undefined,
  lastUsedKey: string | null | undefined
): string {
  const lastUsed = findModel(models, lastUsedKey);
  if (lastUsed) return modelKey(lastUsed);

  // 'localWhisper' in the setting is the 'whisper' provider of the model list.
  const provider = configured?.provider === 'localWhisper' ? 'whisper' : configured?.provider;
  const fromSetting = models.find((model) => model.provider === provider && model.name === configured?.model);
  if (fromSetting) return modelKey(fromSetting);

  const ready = models.find((model) => !model.needsDownload);
  const fallback = ready ?? models[0];
  return fallback ? modelKey(fallback) : '';
}

/** What Qwen3-ASR is for, shown under the model list while it is selected. */
export const QWEN_ASR_MODEL_HINT = 'Understands Cantonese, Mandarin and English, also mixed in one meeting.';

/**
 * One line about the selected model for the space under the model list, or
 * null when there is nothing particular to say about it.
 */
export function modelHintFor(model: ModelOption | undefined): string | null {
  return model?.provider === QWEN_ASR_PROVIDER ? QWEN_ASR_MODEL_HINT : null;
}

/**
 * Label of a model in a dialog's list. Kept short: the list is as narrow as
 * the dialog, and a label that does not fit is cut off.
 */
export function modelOptionLabel(model: ModelOption): string {
  const size = model.size_mb >= 1024 ? `${(model.size_mb / 1024).toFixed(1)} GB` : `${Math.round(model.size_mb)} MB`;
  return model.needsDownload
    ? `${model.displayName} (${size}, not downloaded)`
    : `${model.displayName} (${size})`;
}

export function readLastModelKey(): string | null {
  if (typeof window === 'undefined') return null;
  try {
    return window.localStorage.getItem(LAST_BATCH_MODEL_KEY);
  } catch {
    return null;
  }
}

export function writeLastModelKey(key: string | null | undefined): void {
  if (typeof window === 'undefined' || !key) return;
  try {
    window.localStorage.setItem(LAST_BATCH_MODEL_KEY, key);
  } catch {
    // Remembering the model is a convenience; the dialog still works without it.
  }
}
