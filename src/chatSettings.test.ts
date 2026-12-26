import { describe, expect, it } from 'vitest';
import {
  loadSavedModel,
  loadSavedProvider,
  pickInitialModel,
  pickInitialProvider,
  saveModel,
  saveProvider,
  type StorageLike,
} from './chatSettings';

function createMemoryStorage(): StorageLike {
  const map = new Map<string, string>();
  return {
    getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => {
      map.set(k, v);
    },
  };
}

describe('chatSettings localStorage persistence', () => {
  it('persists and restores provider and per-provider model selections', () => {
    const store = createMemoryStorage();
    saveProvider('gemini', store);
    saveModel('gemini', 'gemini-2.5-pro', store);
    saveModel('anthropic', 'claude-sonnet-4', store);

    expect(loadSavedProvider(store)).toBe('gemini');
    expect(loadSavedModel('gemini', store)).toBe('gemini-2.5-pro');
    expect(loadSavedModel('anthropic', store)).toBe('claude-sonnet-4');

    expect(pickInitialProvider(['anthropic', 'gemini', 'openai'], '', store)).toBe('gemini');
    expect(
      pickInitialModel('gemini', ['gemini-2.5-flash', 'gemini-2.5-pro'], '', store)
    ).toBe('gemini-2.5-pro');
    expect(
      pickInitialModel('anthropic', ['claude-haiku-4', 'claude-sonnet-4'], '', store)
    ).toBe('claude-sonnet-4');
  });

  it('falls back to first available option when saved choice is unavailable', () => {
    const store = createMemoryStorage();
    saveProvider('xai', store);
    saveModel('openai', 'gpt-4o-mini', store);

    expect(pickInitialProvider(['anthropic', 'openai'], '', store)).toBe('anthropic');
    expect(pickInitialModel('openai', ['gpt-5', 'o3'], '', store)).toBe('gpt-5');
  });
});
