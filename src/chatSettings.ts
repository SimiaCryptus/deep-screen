export const CHAT_PROVIDER_STORAGE_KEY = 'dscr:chat:provider';
export const CHAT_MODEL_STORAGE_KEY = 'dscr:chat:model';
export const CHAT_MODELS_BY_PROVIDER_KEY = 'dscr:chat:modelsByProvider';

export interface StorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

function getStorage(storage?: StorageLike): StorageLike | null {
  if (storage) return storage;
  if (typeof window === 'undefined') return null;
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

export function loadSavedProvider(storage?: StorageLike): string {
  const s = getStorage(storage);
  if (!s) return '';
  try {
    return s.getItem(CHAT_PROVIDER_STORAGE_KEY)?.trim() ?? '';
  } catch {
    return '';
  }
}

export function saveProvider(provider: string, storage?: StorageLike): void {
  const s = getStorage(storage);
  if (!s || !provider.trim()) return;
  try {
    s.setItem(CHAT_PROVIDER_STORAGE_KEY, provider.trim());
  } catch {
    // ignore storage quota / private mode errors
  }
}

function loadModelsMap(storage?: StorageLike): Record<string, string> {
  const s = getStorage(storage);
  if (!s) return {};
  try {
    const raw = s.getItem(CHAT_MODELS_BY_PROVIDER_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
      const out: Record<string, string> = {};
      for (const [k, v] of Object.entries(parsed)) {
        if (typeof v === 'string' && v.trim()) out[k] = v.trim();
      }
      return out;
    }
  } catch {
    // ignore malformed json
  }
  return {};
}

export function loadSavedModel(provider: string, storage?: StorageLike): string {
  const s = getStorage(storage);
  if (!s) return '';
  const byProvider = loadModelsMap(s);
  if (provider && byProvider[provider]) {
    return byProvider[provider];
  }
  try {
    return s.getItem(CHAT_MODEL_STORAGE_KEY)?.trim() ?? '';
  } catch {
    return '';
  }
}

export function saveModel(provider: string, model: string, storage?: StorageLike): void {
  const s = getStorage(storage);
  if (!s || !model.trim()) return;
  const trimmed = model.trim();
  try {
    s.setItem(CHAT_MODEL_STORAGE_KEY, trimmed);
    if (provider.trim()) {
      const map = loadModelsMap(s);
      map[provider.trim()] = trimmed;
      s.setItem(CHAT_MODELS_BY_PROVIDER_KEY, JSON.stringify(map));
    }
  } catch {
    // ignore storage quota / private mode errors
  }
}

export function pickInitialProvider(
  configuredProviders: string[],
  currentProvider: string,
  storage?: StorageLike
): string {
  if (configuredProviders.length === 0) return currentProvider;
  if (currentProvider && configuredProviders.includes(currentProvider)) {
    return currentProvider;
  }
  const saved = loadSavedProvider(storage);
  if (saved && configuredProviders.includes(saved)) {
    return saved;
  }
  return configuredProviders[0];
}

export function pickInitialModel(
  provider: string,
  availableModels: string[],
  currentModel: string,
  storage?: StorageLike
): string {
  if (availableModels.length === 0) return '';
  const saved = loadSavedModel(provider, storage);
  if (saved && availableModels.includes(saved)) {
    return saved;
  }
  if (currentModel && availableModels.includes(currentModel)) {
    return currentModel;
  }
  return availableModels[0];
}
