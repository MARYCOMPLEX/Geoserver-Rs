/**
 * GeoServer-RS Studio 16-Language Locale Registry & Document Direction Helpers
 * 100% offline BCP-47 registry supporting LTR and RTL (ar-SA) scripts.
 */

export type LocaleDirection = 'ltr' | 'rtl';

export type LocaleCode =
  | 'en-US'
  | 'zh-CN'
  | 'zh-TW'
  | 'ja-JP'
  | 'ko-KR'
  | 'de-DE'
  | 'fr-FR'
  | 'es-ES'
  | 'pt-BR'
  | 'ru-RU'
  | 'ar-SA'
  | 'it-IT'
  | 'tr-TR'
  | 'vi-VN'
  | 'id-ID'
  | 'hi-IN';

export interface LocaleMeta {
  readonly code: LocaleCode;
  readonly label: string;
  readonly englishName: string;
  readonly shortCode: string;
  readonly dir: LocaleDirection;
}

export const LOCALE_STORAGE_KEY = 'geoserver_rs.locale';

export const SUPPORTED_LOCALES: readonly LocaleMeta[] = [
  { code: 'en-US', label: 'English', englishName: 'English (US)', shortCode: 'EN', dir: 'ltr' },
  { code: 'zh-CN', label: '简体中文', englishName: 'Chinese (Simplified)', shortCode: 'ZH', dir: 'ltr' },
  { code: 'zh-TW', label: '繁體中文', englishName: 'Chinese (Traditional)', shortCode: 'TW', dir: 'ltr' },
  { code: 'ja-JP', label: '日本語', englishName: 'Japanese', shortCode: 'JA', dir: 'ltr' },
  { code: 'ko-KR', label: '한국어', englishName: 'Korean', shortCode: 'KO', dir: 'ltr' },
  { code: 'de-DE', label: 'Deutsch', englishName: 'German', shortCode: 'DE', dir: 'ltr' },
  { code: 'fr-FR', label: 'Français', englishName: 'French', shortCode: 'FR', dir: 'ltr' },
  { code: 'es-ES', label: 'Español', englishName: 'Spanish', shortCode: 'ES', dir: 'ltr' },
  { code: 'pt-BR', label: 'Português', englishName: 'Portuguese (Brazil)', shortCode: 'PT', dir: 'ltr' },
  { code: 'ru-RU', label: 'Русский', englishName: 'Russian', shortCode: 'RU', dir: 'ltr' },
  { code: 'ar-SA', label: 'العربية', englishName: 'Arabic', shortCode: 'AR', dir: 'rtl' },
  { code: 'it-IT', label: 'Italiano', englishName: 'Italian', shortCode: 'IT', dir: 'ltr' },
  { code: 'tr-TR', label: 'Türkçe', englishName: 'Turkish', shortCode: 'TR', dir: 'ltr' },
  { code: 'vi-VN', label: 'Tiếng Việt', englishName: 'Vietnamese', shortCode: 'VI', dir: 'ltr' },
  { code: 'id-ID', label: 'Bahasa Indonesia', englishName: 'Indonesian', shortCode: 'ID', dir: 'ltr' },
  { code: 'hi-IN', label: 'हिन्दी', englishName: 'Hindi', shortCode: 'HI', dir: 'ltr' },
] as const;

const DEFAULT_LOCALE_META: LocaleMeta = SUPPORTED_LOCALES[0]!;

const LOCALE_META_MAP: Record<LocaleCode, LocaleMeta> = SUPPORTED_LOCALES.reduce(
  (acc, item) => {
    acc[item.code] = item;
    return acc;
  },
  {} as Record<LocaleCode, LocaleMeta>,
);

const LOWER_CODE_MAP: ReadonlyMap<string, LocaleCode> = new Map(
  SUPPORTED_LOCALES.map((item) => [item.code.toLowerCase(), item.code]),
);

const PRIMARY_LANG_MAP: Readonly<Record<string, LocaleCode>> = {
  en: 'en-US',
  zh: 'zh-CN',
  ja: 'ja-JP',
  ko: 'ko-KR',
  de: 'de-DE',
  fr: 'fr-FR',
  es: 'es-ES',
  pt: 'pt-BR',
  ru: 'ru-RU',
  ar: 'ar-SA',
  it: 'it-IT',
  tr: 'tr-TR',
  vi: 'vi-VN',
  id: 'id-ID',
  in: 'id-ID',
  hi: 'hi-IN',
};

export function isSupportedLocaleCode(raw: string | null | undefined): raw is LocaleCode {
  if (!raw) return false;
  return Object.prototype.hasOwnProperty.call(LOCALE_META_MAP, raw);
}

export function getLocaleMeta(code: LocaleCode): LocaleMeta {
  return LOCALE_META_MAP[code] ?? DEFAULT_LOCALE_META;
}

/**
 * Matches a raw BCP-47 / browser locale string to one of the 16 supported codes,
 * returning `null` if unrecognized.
 */
export function matchLocaleCode(raw: string | null | undefined): LocaleCode | null {
  if (!raw) return null;
  const cleaned = raw.trim().replace(/_/g, '-');
  if (!cleaned) return null;

  const lower = cleaned.toLowerCase();
  const exact = LOWER_CODE_MAP.get(lower);
  if (exact) return exact;

  if (
    lower === 'zh-tw' ||
    lower.startsWith('zh-tw-') ||
    lower === 'zh-hk' ||
    lower.startsWith('zh-hk-') ||
    lower === 'zh-mo' ||
    lower.startsWith('zh-mo-') ||
    lower.startsWith('zh-hant')
  ) {
    return 'zh-TW';
  }

  if (lower === 'zh' || lower.startsWith('zh-')) {
    return 'zh-CN';
  }

  const primary = lower.split('-')[0] ?? '';
  const mapped = PRIMARY_LANG_MAP[primary];
  return mapped ?? null;
}

/**
 * Normalizes any persisted or browser locale string into a supported `LocaleCode`.
 */
export function normalizeLocaleCode(
  raw: string | null | undefined,
  fallback: LocaleCode = 'en-US',
): LocaleCode {
  return matchLocaleCode(raw) ?? fallback;
}

/**
 * Resolves the initial UI locale from `localStorage` or browser preferences.
 */
export function detectInitialLocale(): LocaleCode {
  try {
    if (typeof window !== 'undefined') {
      const saved = window.localStorage.getItem(LOCALE_STORAGE_KEY);
      if (saved) return normalizeLocaleCode(saved);
    }
  } catch {
    // ignore storage access errors in restricted webviews
  }

  if (typeof navigator !== 'undefined') {
    const candidates =
      Array.isArray(navigator.languages) && navigator.languages.length > 0
        ? navigator.languages
        : [navigator.language];
    for (const candidate of candidates) {
      const matched = matchLocaleCode(candidate);
      if (matched) return matched;
    }
    if (navigator.language) {
      return normalizeLocaleCode(navigator.language);
    }
  }

  return 'en-US';
}

/**
 * Synchronizes `<html lang="..." dir="...">` with the active locale metadata.
 */
export function applyLocaleToDocument(code: LocaleCode): void {
  if (typeof document === 'undefined') return;
  const meta = getLocaleMeta(code);
  const root = document.documentElement;
  root.lang = meta.code;
  root.dir = meta.dir;
}
