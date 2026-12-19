// Tiny dependency-free lexer for the code editors: enough to color comments,
// strings, numbers, keywords and function names without altering any glyphs.
export type Language = 'cpp' | 'python' | 'rhai' | 'json';
export type TokenType = 'plain' | 'comment' | 'string' | 'number' | 'keyword' | 'type' | 'function' | 'property' | 'preprocessor';
export type Token = { type: TokenType; value: string };

const CPP_KEYWORDS = new Set(
  'alignas alignof auto break case catch class const constexpr continue default delete do else enum explicit export extern false for friend goto if inline long mutable namespace new noexcept nullptr operator private protected public register return short signed sizeof static struct switch template this throw true try typedef typename union unsigned using virtual volatile while'.split(' '),
);
const CPP_TYPES = new Set(
  'bool char double float int long short signed unsigned void size_t uint8_t uint16_t uint32_t uint64_t int8_t int16_t int32_t int64_t String Stream'.split(' '),
);
const PY_KEYWORDS = new Set(
  'False None True and as assert async await break class continue def del elif else except finally for from global if import in is lambda nonlocal not or pass raise return try while with yield match case'.split(' '),
);
const PY_TYPES = new Set('int float str bool list dict set tuple bytes bytearray object'.split(' '));
const RHAI_KEYWORDS = new Set(
  'fn let const if else return while for in loop break continue true false import as export switch do until try catch throw this private global'.split(' '),
);
const RHAI_TYPES = new Set('int float bool string array map char unit blob'.split(' '));
const JSON_KEYWORDS = new Set(['true', 'false', 'null']);

const isIdentStart = (c: string) => /[A-Za-z_$]/.test(c);
const isIdent = (c: string) => /[A-Za-z0-9_$]/.test(c);

export function tokenize(source: string, language: Language): Token[] {
  const out: Token[] = [];
  const push = (type: TokenType, value: string) => {
    if (!value) return;
    const last = out[out.length - 1];
    if (last && last.type === type) last.value += value;
    else out.push({ type, value });
  };
  const n = source.length;
  let i = 0;
  let lastWord: string | null = null;

  const scanQuoted = (start: number, quote: string, multiline: boolean) => {
    let j = start + quote.length;
    while (j < n) {
      if (source[j] === '\\') {
        j += 2;
        continue;
      }
      if (source.startsWith(quote, j)) return j + quote.length;
      if (!multiline && source[j] === '\n') return j;
      j++;
    }
    return n;
  };
  const lineStart = (at: number) => {
    for (let j = at - 1; j >= 0 && source[j] !== '\n'; j--) if (source[j] !== ' ' && source[j] !== '\t' && source[j] !== '\r') return false;
    return true;
  };

  const keywords = language === 'cpp' ? CPP_KEYWORDS : language === 'python' ? PY_KEYWORDS : language === 'rhai' ? RHAI_KEYWORDS : JSON_KEYWORDS;
  const types = language === 'cpp' ? CPP_TYPES : language === 'python' ? PY_TYPES : language === 'rhai' ? RHAI_TYPES : new Set<string>();

  while (i < n) {
    const rest = source.slice(i);
    const ch = source[i];

    const ws = /^\s+/.exec(rest);
    if (ws) {
      push('plain', ws[0]);
      i += ws[0].length;
      continue;
    }

    if (language !== 'json') {
      if ((language === 'cpp' || language === 'rhai') && rest.startsWith('//')) {
        const end = source.indexOf('\n', i);
        const value = source.slice(i, end < 0 ? n : end);
        push('comment', value);
        i += value.length;
        lastWord = null;
        continue;
      }
      if ((language === 'cpp' || language === 'rhai') && rest.startsWith('/*')) {
        const end = source.indexOf('*/', i + 2);
        const value = source.slice(i, end < 0 ? n : end + 2);
        push('comment', value);
        i += value.length;
        lastWord = null;
        continue;
      }
      if (language === 'python' && ch === '#') {
        const end = source.indexOf('\n', i);
        const value = source.slice(i, end < 0 ? n : end);
        push('comment', value);
        i += value.length;
        lastWord = null;
        continue;
      }
      if (language === 'cpp' && ch === '#' && lineStart(i)) {
        const end = source.indexOf('\n', i);
        const value = source.slice(i, end < 0 ? n : end);
        push('preprocessor', value);
        i += value.length;
        lastWord = null;
        continue;
      }
    }

    if (language === 'python' && /[rRbBuUfF]/.test(ch)) {
      const prefix = /^(?:[rRbBuUfF]{1,2})?("""|'''|"|')/.exec(rest);
      if (prefix) {
        const quote = prefix[1];
        const end = scanQuoted(i + prefix[0].length - quote.length, quote, quote.length === 3);
        const value = source.slice(i, end);
        push('string', value);
        i = end;
        lastWord = null;
        continue;
      }
    }

    if ((language === 'json' && ch === '"') || (language === 'python' && (ch === '"' || ch === "'")) || ((language === 'cpp' || language === 'rhai') && (ch === '"' || ch === "'" || (language === 'rhai' && ch === '`')))) {
      const quote = language === 'python' && rest.startsWith('"""') ? '"""' : language === 'python' && rest.startsWith("'''") ? "'''" : ch;
      const end = scanQuoted(i, quote, quote.length === 3 || (language === 'rhai' && quote === '`'));
      const value = source.slice(i, end);
      if (language === 'json') {
        let k = end;
        while (k < n && /\s/.test(source[k])) k++;
        push(source[k] === ':' ? 'property' : 'string', value);
      } else {
        push('string', value);
      }
      i = end;
      lastWord = null;
      continue;
    }

    if ((/[0-9]/.test(ch) || (language === 'json' && ch === '-' && /[0-9]/.test(source[i + 1] ?? '')))) {
      const m =
        language === 'json'
          ? /^-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?/.exec(rest)
          : /^(?:0[xX][0-9a-fA-F]+|0[bB][01]+|\d+(?:\.\d+)?(?:[eE][+-]?\d+)?[fFuUlL]*)/.exec(rest);
      if (m) {
        push('number', m[0]);
        i += m[0].length;
        lastWord = null;
        continue;
      }
    }

    if (isIdentStart(ch)) {
      let j = i + 1;
      while (j < n && isIdent(source[j])) j++;
      const word = source.slice(i, j);
      let type: TokenType = 'plain';
      if (language === 'json') {
        if (JSON_KEYWORDS.has(word)) type = 'keyword';
      } else if (types.has(word)) {
        type = 'type';
      } else if (keywords.has(word)) {
        type = 'keyword';
      } else if (lastWord === 'fn' || lastWord === 'def' || lastWord === 'class') {
        type = language === 'python' && lastWord === 'class' ? 'type' : 'function';
      } else {
        let k = j;
        while (k < n && (source[k] === ' ' || source[k] === '\t' || source[k] === '\r')) k++;
        if (source[k] === '(') type = 'function';
      }
      push(type, word);
      lastWord = word;
      i = j;
      continue;
    }

    push('plain', ch);
    lastWord = null;
    i++;
  }
  return out;
}
