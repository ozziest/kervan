// Validation messages in English and Turkish, and the language picked from Accept-Language.

export type Lang = 'en' | 'tr';
export const LANGUAGES: Lang[] = ['en', 'tr'];
export const DEFAULT_LANG: Lang = 'en';

const en: Record<string, string> = {
  required: 'The {field} field is required.',
  integer: 'The {field} must be an integer.',
  email: 'The {field} format is invalid.',
  'min.chars': 'The {field} must be at least {n} characters.',
  'min.number': 'The {field} must be at least {n}.',
  'max.chars': 'The {field} may not be greater than {n} characters.',
  'max.number': 'The {field} may not be greater than {n}.',
  between: 'The {field} field must be between {low} and {high}.',
  not_allowed: 'The {field} field is not allowed.',
  reference: 'Invalid value: {field} = {value}',
  'type.null': 'The {field} field cannot be null.',
  'type.integer': 'The {field} must be an integer.',
  'type.int32': 'The {field} must be a 32-bit integer.',
  'type.boolean': 'The {field} must be true or false.',
  'type.string': 'The {field} must be a string.',
  'type.max_chars': 'The {field} must be at most {max} characters.',
  'type.timestamp': 'The {field} must be an RFC 3339 timestamp.',
};

const tr: Record<string, string> = {
  required: '{field} alanı zorunludur.',
  integer: '{field} bir tam sayı olmalıdır.',
  email: '{field} biçimi geçersiz.',
  'min.chars': '{field} en az {n} karakter olmalıdır.',
  'min.number': '{field} en az {n} olmalıdır.',
  'max.chars': '{field} en fazla {n} karakter olabilir.',
  'max.number': '{field} en fazla {n} olabilir.',
  between: '{field} alanı {low} ile {high} arasında olmalıdır.',
  not_allowed: '{field} alanı gönderilemez.',
  reference: 'Geçersiz değer: {field} = {value}',
  'type.null': '{field} alanı boş (null) olamaz.',
  'type.integer': '{field} bir tam sayı olmalıdır.',
  'type.int32': '{field} 32 bitlik bir tam sayı olmalıdır.',
  'type.boolean': '{field} true veya false olmalıdır.',
  'type.string': '{field} bir metin olmalıdır.',
  'type.max_chars': '{field} en fazla {max} karakter olmalıdır.',
  'type.timestamp': '{field} bir RFC 3339 zaman damgası olmalıdır.',
};

const CATALOGS: Record<Lang, Record<string, string>> = { en, tr };

export type Message = { key: string; args: Record<string, string | number> };

export const message = (key: string, args: Record<string, string | number>): Message => ({
  key,
  args,
});

export function render(msg: Message, lang: Lang): string {
  const template = CATALOGS[lang][msg.key] ?? en[msg.key] ?? msg.key;
  return template.replace(/\{(\w+)\}/g, (_, name) => String(msg.args[name] ?? `{${name}}`));
}

/**
 * Accept-Language → one of LANGUAGES: preferences by q, an exact tag first, then a base
 * language; the perfect match wins when its q is at least the base match's.
 */
export function negotiate(header: string | undefined): Lang {
  const raw = header?.trim();
  if (!raw || raw === '*') return DEFAULT_LANG;
  const prefs = raw
    .split(',')
    .slice(0, 20)
    .map((part) => {
      const [tag, ...params] = part.split(';').map((p) => p.trim());
      const qParam = params.find((p) => p.startsWith('q='));
      let q = 1;
      if (qParam) {
        const parsed = Number(qParam.slice(2).trim());
        q = Number.isFinite(parsed) && parsed >= 0 && parsed <= 1 ? parsed : 0;
      }
      return { tag: tag.toLowerCase(), q };
    })
    .filter((p) => p.tag && p.tag !== '*' && p.q > 0)
    .sort((a, b) => b.q - a.q);
  const perfect = prefs.find((p) => LANGUAGES.includes(p.tag as Lang));
  const base = prefs.find((p) => LANGUAGES.includes(p.tag.split('-')[0] as Lang));
  if (perfect && base) {
    return (perfect.q >= base.q ? perfect.tag : base.tag.split('-')[0]) as Lang;
  }
  if (perfect) return perfect.tag as Lang;
  if (base) return base.tag.split('-')[0] as Lang;
  return DEFAULT_LANG;
}
