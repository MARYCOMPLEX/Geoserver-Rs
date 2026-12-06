/**
 * Offline Phrase Translation Engine for GeoServer-RS Studio `useStudioTr()`
 *
 * Lazily loads compiled local phrase bundles (`./phrases/<locale>.json`) via Vite's
 * `import.meta.glob`, supporting both O(1) exact lookups and dynamic `{0}`/`{1}`
 * interpolated template matching sorted by literal specificity descending.
 */

import type { LocaleCode } from './locales';

type PhraseDict = Record<string, string>;
type PhraseJsonModule = { default?: unknown } | Record<string, unknown>;

export interface CompiledTemplateMatcher {
  regex: RegExp;
  template: string;
  slots: number[];
  literalLength: number;
}

interface CompiledPhraseBundle {
  exactMap: Record<string, string>;
  templateMatchers: CompiledTemplateMatcher[];
}

const PLACEHOLDER_REGEX = /\{(\d+)\}/g;
const HAS_PLACEHOLDER_REGEX = /\{\d+\}/;

const phraseLoaders = import.meta.glob<PhraseJsonModule>('./phrases/*.json');

const phraseCache = new Map<LocaleCode, CompiledPhraseBundle>();
const pendingLoads = new Map<LocaleCode, Promise<void>>();

function escapeRegExp(literal: string): string {
  return literal.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function compileTemplateMatcher(
  key: string,
  template: string,
): CompiledTemplateMatcher | null {
  PLACEHOLDER_REGEX.lastIndex = 0;
  let lastIndex = 0;
  let literalLength = 0;
  const parts: string[] = [];
  const slots: number[] = [];

  let match: RegExpExecArray | null;
  while ((match = PLACEHOLDER_REGEX.exec(key)) !== null) {
    const literalSegment = key.slice(lastIndex, match.index);
    parts.push(escapeRegExp(literalSegment));
    literalLength += literalSegment.length;
    slots.push(Number(match[1]));
    parts.push('([\\s\\S]+?)');
    lastIndex = match.index + match[0].length;
  }

  if (slots.length === 0) return null;

  const trailingSegment = key.slice(lastIndex);
  parts.push(escapeRegExp(trailingSegment));
  literalLength += trailingSegment.length;

  return {
    regex: new RegExp(`^${parts.join('')}$`),
    template,
    slots,
    literalLength,
  };
}

function extractPhraseDict(mod: unknown): PhraseDict {
  if (!mod || typeof mod !== 'object') {
    return Object.create(null) as PhraseDict;
  }
  const source =
    'default' in mod && mod.default && typeof mod.default === 'object'
      ? (mod.default as Record<string, unknown>)
      : (mod as Record<string, unknown>);

  const dict: PhraseDict = Object.create(null) as PhraseDict;
  for (const [key, value] of Object.entries(source)) {
    if (typeof value === 'string') {
      dict[key] = value;
    }
  }
  return dict;
}

function compilePhraseBundle(dict: PhraseDict): CompiledPhraseBundle {
  const exactMap: Record<string, string> = Object.create(null) as Record<string, string>;
  const templateMatchers: CompiledTemplateMatcher[] = [];

  for (const [key, translated] of Object.entries(dict)) {
    exactMap[key] = translated;
    if (HAS_PLACEHOLDER_REGEX.test(key)) {
      const compiled = compileTemplateMatcher(key, translated);
      if (compiled) {
        templateMatchers.push(compiled);
      }
    }
  }

  templateMatchers.sort((a, b) => {
    if (b.literalLength !== a.literalLength) {
      return b.literalLength - a.literalLength;
    }
    if (a.slots.length !== b.slots.length) {
      return a.slots.length - b.slots.length;
    }
    return b.template.length - a.template.length;
  });

  return { exactMap, templateMatchers };
}

/**
 * Ensures the offline phrase bundle for `code` is loaded and compiled in memory.
 * `en-US` and `zh-CN` are inline zero-cost no-ops.
 */
export async function loadLocalePhrases(code: LocaleCode): Promise<void> {
  if (code === 'en-US' || code === 'zh-CN') return;
  if (phraseCache.has(code)) return;

  const inflight = pendingLoads.get(code);
  if (inflight) return inflight;

  const loader = phraseLoaders[`./phrases/${code}.json`];
  if (!loader) {
    phraseCache.set(code, {
      exactMap: Object.create(null) as Record<string, string>,
      templateMatchers: [],
    });
    return;
  }

  const task = (async () => {
    try {
      const mod = await loader();
      const dict = extractPhraseDict(mod);
      phraseCache.set(code, compilePhraseBundle(dict));
    } catch (err) {
      console.warn(`[i18n] Failed to load phrase bundle for ${code}:`, err);
      phraseCache.set(code, {
        exactMap: Object.create(null) as Record<string, string>,
        templateMatchers: [],
      });
    } finally {
      pendingLoads.delete(code);
    }
  })();

  pendingLoads.set(code, task);
  return task;
}

export function hasLoadedLocalePhrases(code: LocaleCode): boolean {
  if (code === 'en-US' || code === 'zh-CN') return true;
  return phraseCache.has(code);
}

/**
 * Resolves a Studio phrase (`en`, `zh`) for any of the 16 supported locales.
 */
export function translatePhrase(locale: LocaleCode, en: string, zh: string): string {
  if (locale === 'en-US') return en;
  if (locale === 'zh-CN') return zh;
  if (!en) return en;

  const bundle = phraseCache.get(locale);
  if (!bundle) return en;

  const exact = bundle.exactMap[en];
  if (typeof exact === 'string') {
    return exact;
  }

  for (const matcher of bundle.templateMatchers) {
    const matched = matcher.regex.exec(en);
    if (!matched) continue;

    // Prevent short generic templates (e.g. "Copy {0}") from hijacking unrelated full sentences
    if (matcher.literalLength < 8) {
      let looksLikeHijack = false;
      for (let i = 0; i < matcher.slots.length; i += 1) {
        const cap = matched[i + 1] ?? '';
        if (cap.length > 48 || /[.?!。！？]\s/.test(cap)) {
          looksLikeHijack = true;
          break;
        }
      }
      if (looksLikeHijack) continue;
    }

    const slotValues = new Map<number, string>();
    for (let i = 0; i < matcher.slots.length; i += 1) {
      const slotIndex = matcher.slots[i];
      const captured = matched[i + 1];
      if (slotIndex !== undefined && captured !== undefined) {
        slotValues.set(slotIndex, captured);
      }
    }

    return matcher.template.replace(/\{(\d+)\}/g, (token, rawIdx: string) => {
      const val = slotValues.get(Number(rawIdx));
      return val !== undefined ? val : token;
    });
  }

  return en;
}
