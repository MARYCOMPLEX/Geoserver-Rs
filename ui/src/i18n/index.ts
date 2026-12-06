import i18n from 'i18next';
import { initReactI18next } from 'react-i18next';
import zhCN from './zh-CN.json';
import enUS from './en-US.json';
import {
  applyLocaleToDocument,
  detectInitialLocale,
  normalizeLocaleCode,
  type LocaleCode,
} from './locales';
import { loadLocalePhrases } from './phraseEngine';

type MessageJsonModule = { default?: Record<string, unknown> } | Record<string, unknown>;

export const resources = {
  'zh-CN': { translation: zhCN },
  'en-US': { translation: enUS },
} as const;

const messageLoaders = import.meta.glob<MessageJsonModule>('./messages/*.json');
const loadedMessageBundles = new Set<LocaleCode>(['en-US', 'zh-CN']);
const pendingMessageLoads = new Map<LocaleCode, Promise<void>>();

const initialLocale = detectInitialLocale();
applyLocaleToDocument(initialLocale);

const i18nReady = i18n.use(initReactI18next).init({
  resources,
  lng: initialLocale,
  fallbackLng: 'en-US',
  load: 'currentOnly',
  interpolation: {
    escapeValue: false,
  },
});

async function loadMessageBundle(code: LocaleCode): Promise<void> {
  if (loadedMessageBundles.has(code)) return;

  const inflight = pendingMessageLoads.get(code);
  if (inflight) return inflight;

  const loader = messageLoaders[`./messages/${code}.json`];
  if (!loader) {
    loadedMessageBundles.add(code);
    return;
  }

  const task = (async () => {
    try {
      const mod = await loader();
      const data =
        mod && typeof mod === 'object' && 'default' in mod && mod.default
          ? mod.default
          : mod;
      if (data && typeof data === 'object') {
        i18n.addResourceBundle(code, 'translation', data, true, true);
      }
    } catch (err) {
      console.warn(`[i18n] Failed to load message bundle for ${code}:`, err);
    } finally {
      loadedMessageBundles.add(code);
      pendingMessageLoads.delete(code);
    }
  })();

  pendingMessageLoads.set(code, task);
  return task;
}

let activeSwitchSeq = 0;

/**
 * Lazily loads both the i18next message bundle (`messages/<code>.json`) and
 * Studio phrase table (`phrases/<code>.json`), activates the language in i18next,
 * and updates `<html lang dir>`. Safe against rapid concurrent switches.
 */
export async function ensureLocaleLoaded(code: LocaleCode): Promise<void> {
  const normalized = normalizeLocaleCode(code);
  const switchSeq = ++activeSwitchSeq;

  await i18nReady;
  await Promise.all([loadMessageBundle(normalized), loadLocalePhrases(normalized)]);

  if (switchSeq !== activeSwitchSeq) return;

  applyLocaleToDocument(normalized);
  await i18n.changeLanguage(normalized);
}

export {
  SUPPORTED_LOCALES,
  applyLocaleToDocument,
  getLocaleMeta,
  normalizeLocaleCode,
  type LocaleCode,
  type LocaleMeta,
} from './locales';

export default i18n;
