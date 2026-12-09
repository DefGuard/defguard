import '@testing-library/jest-dom/vitest';
import { cleanup } from '@testing-library/react';
import { afterEach } from 'vitest';
import { baseLocale, overwriteGetLocale } from '../src/paraglide/runtime';

// Pin the locale so paraglide message getters don't resolve a strategy (cookie/localStorage)
// that isn't available in the jsdom test environment.
overwriteGetLocale(() => baseLocale);

const createMemoryStorage = (): Storage => {
  const data = new Map<string, string>();
  return {
    get length() {
      return data.size;
    },
    clear: () => {
      data.clear();
    },
    getItem: (key) => data.get(key) ?? null,
    key: (index) => [...data.keys()][index] ?? null,
    removeItem: (key) => {
      data.delete(key);
    },
    setItem: (key, value) => {
      data.set(key, String(value));
    },
  };
};

// node exposes its own localStorage global without a backing file, which shadows jsdom's
Object.defineProperty(globalThis, 'localStorage', {
  value: createMemoryStorage(),
  configurable: true,
});

afterEach(() => {
  cleanup();
});
