// The script sandbox: Postman's `pm.*` API, a chai-shaped `expect`, the
// legacy Postman globals, and small polyfills QuickJS lacks.
//
// The host injects one JSON string as `__AM_CTX` before this runs, and reads
// everything back through `__am_finish()`, which returns one JSON string.
// Native hooks (all optional to call): `__am_send_queue(id, json)`,
// `__am_digest(alg, hex)`, `__am_hmac(alg, keyHex, dataHex)`, `__am_uuid()`,
// `__am_random_hex(bytes)`.
(function (global) {
  'use strict';

  const CTX = JSON.parse(global.__AM_CTX);
  delete global.__AM_CTX;

  const IS_PRE = CTX.event === 'prerequest';
  const hasOwn = (obj, key) => obj != null && Object.prototype.hasOwnProperty.call(obj, key);

  const state = {
    tests: [],
    console: [],
    /** Variables set (string) or unset (null) during this run, in order. */
    vars: new Map(),
    headerOps: [],
    next: null,
    skip: false,
    error: null,
    timers: [],
    timerSeq: 0,
    sends: new Map(),
    sendSeq: 0,
    consoleChars: 0,
    consoleDropped: 0,
  };

  // A script logging in a loop for its five seconds made millions of lines,
  // all kept with the result and laid out by the console view.
  const CONSOLE_LINES = 5000;
  const CONSOLE_CHARS = 1000000;
  const LINE_CHARS = 100000;
  // pm.sendRequest calls not yet answered. They run one at a time.
  const SENDS_WAITING = 1000;

  function message(err) {
    if (err instanceof Error) return err.message;
    if (err && typeof err === 'object' && typeof err.message === 'string') return err.message;
    return String(err);
  }

  function recordError(err) {
    if (state.error === null) state.error = message(err);
  }

  // ---------------------------------------------------------------- formatting

  function show(value) {
    if (typeof value === 'string') return JSON.stringify(value);
    if (value === undefined) return 'undefined';
    if (typeof value === 'function') return value.name ? '[Function ' + value.name + ']' : '[Function]';
    if (typeof value === 'number' && !Number.isFinite(value)) return String(value);
    if (typeof value === 'bigint' || typeof value === 'symbol') return String(value);
    if (value instanceof RegExp) return String(value);
    if (value instanceof Error) return value.name + ': ' + value.message;
    try {
      const text = JSON.stringify(value);
      if (text === undefined) return String(value);
      return text.length > 200 ? text.slice(0, 200) + '…' : text;
    } catch (_) {
      return String(value);
    }
  }

  function preview(value) {
    if (typeof value === 'string') return value;
    if (value === undefined) return 'undefined';
    if (typeof value === 'function' || typeof value === 'symbol' || typeof value === 'bigint') return String(value);
    if (value instanceof Error) return value.name + ': ' + value.message;
    try {
      const text = JSON.stringify(value, null, 2);
      return text === undefined ? String(value) : text;
    } catch (_) {
      return String(value);
    }
  }

  // ------------------------------------------------------------------ console

  function writer(level) {
    return function () {
      const parts = [];
      for (let i = 0; i < arguments.length; i++) parts.push(preview(arguments[i]));
      let text = parts.join(' ');
      if (state.console.length >= CONSOLE_LINES || state.consoleChars >= CONSOLE_CHARS) {
        state.consoleDropped++;
        return;
      }
      if (text.length > LINE_CHARS) text = text.slice(0, LINE_CHARS) + '… (' + (text.length - LINE_CHARS) + ' more characters)';
      state.consoleChars += text.length;
      state.console.push({ level: level, text: text });
    };
  }

  const consoleApi = {
    log: writer('log'),
    info: writer('info'),
    debug: writer('log'),
    trace: writer('log'),
    warn: writer('warn'),
    error: writer('error'),
  };

  // --------------------------------------------------------------- utf8/base64

  function utf8Encode(text) {
    const out = [];
    for (let i = 0; i < text.length; i++) {
      let code = text.charCodeAt(i);
      if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length) {
        const low = text.charCodeAt(i + 1);
        if (low >= 0xdc00 && low <= 0xdfff) {
          code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
          i++;
        }
      }
      if (code < 0x80) out.push(code);
      else if (code < 0x800) out.push(0xc0 | (code >> 6), 0x80 | (code & 63));
      else if (code < 0x10000) out.push(0xe0 | (code >> 12), 0x80 | ((code >> 6) & 63), 0x80 | (code & 63));
      else out.push(0xf0 | (code >> 18), 0x80 | ((code >> 12) & 63), 0x80 | ((code >> 6) & 63), 0x80 | (code & 63));
    }
    return out;
  }

  function utf8Decode(bytes) {
    let out = '';
    for (let i = 0; i < bytes.length; ) {
      const b = bytes[i];
      let code;
      if (b < 0x80) { code = b; i += 1; }
      else if (b >= 0xf0) { code = ((b & 7) << 18) | ((bytes[i + 1] & 63) << 12) | ((bytes[i + 2] & 63) << 6) | (bytes[i + 3] & 63); i += 4; }
      else if (b >= 0xe0) { code = ((b & 15) << 12) | ((bytes[i + 1] & 63) << 6) | (bytes[i + 2] & 63); i += 3; }
      else if (b >= 0xc0) { code = ((b & 31) << 6) | (bytes[i + 1] & 63); i += 2; }
      else { code = 0xfffd; i += 1; }
      out += String.fromCodePoint(code);
    }
    return out;
  }

  const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';

  function bytesToBase64(bytes) {
    let out = '';
    for (let i = 0; i < bytes.length; i += 3) {
      const a = bytes[i], b = bytes[i + 1], c = bytes[i + 2];
      const n = (a << 16) | ((b || 0) << 8) | (c || 0);
      out += B64[(n >> 18) & 63] + B64[(n >> 12) & 63];
      out += b === undefined ? '=' : B64[(n >> 6) & 63];
      out += c === undefined ? '=' : B64[n & 63];
    }
    return out;
  }

  function base64ToBytes(text) {
    const clean = String(text).replace(/[\s=]/g, '').replace(/-/g, '+').replace(/_/g, '/');
    const out = [];
    let buffer = 0, bits = 0;
    for (let i = 0; i < clean.length; i++) {
      const v = B64.indexOf(clean[i]);
      if (v < 0) throw new Error('Invalid base64 input');
      buffer = (buffer << 6) | v;
      bits += 6;
      if (bits >= 8) {
        bits -= 8;
        out.push((buffer >> bits) & 0xff);
      }
    }
    return out;
  }

  function bytesToHex(bytes) {
    let out = '';
    for (let i = 0; i < bytes.length; i++) out += (bytes[i] < 16 ? '0' : '') + bytes[i].toString(16);
    return out;
  }

  function hexToBytes(hex) {
    const out = [];
    for (let i = 0; i + 1 < hex.length; i += 2) out.push(parseInt(hex.substr(i, 2), 16));
    return out;
  }

  function btoa(text) {
    const s = String(text);
    const bytes = [];
    for (let i = 0; i < s.length; i++) {
      const c = s.charCodeAt(i);
      if (c > 255) throw new Error("btoa: the string contains characters outside of the Latin1 range");
      bytes.push(c);
    }
    return bytesToBase64(bytes);
  }

  function atob(text) {
    return base64ToBytes(text).map((b) => String.fromCharCode(b)).join('');
  }

  class TextEncoder {
    get encoding() { return 'utf-8'; }
    encode(text) { return new Uint8Array(utf8Encode(String(text === undefined ? '' : text))); }
  }

  class TextDecoder {
    get encoding() { return 'utf-8'; }
    decode(bytes) {
      if (!bytes) return '';
      return utf8Decode(Array.from(bytes instanceof ArrayBuffer ? new Uint8Array(bytes) : bytes));
    }
  }

  // ----------------------------------------------------------- URL polyfills

  class URLSearchParams {
    constructor(init) {
      this._list = [];
      if (typeof init === 'string') {
        const text = init.charAt(0) === '?' ? init.slice(1) : init;
        for (const pair of text.split('&')) {
          if (!pair) continue;
          const eq = pair.indexOf('=');
          const name = eq < 0 ? pair : pair.slice(0, eq);
          const value = eq < 0 ? '' : pair.slice(eq + 1);
          this._list.push([decodeForm(name), decodeForm(value)]);
        }
      } else if (Array.isArray(init)) {
        for (const pair of init) this._list.push([String(pair[0]), String(pair[1])]);
      } else if (init && typeof init === 'object') {
        for (const key of Object.keys(init)) this._list.push([key, String(init[key])]);
      }
    }
    append(name, value) { this._list.push([String(name), String(value)]); }
    delete(name) { this._list = this._list.filter((p) => p[0] !== name); }
    get(name) { const hit = this._list.find((p) => p[0] === name); return hit ? hit[1] : null; }
    getAll(name) { return this._list.filter((p) => p[0] === name).map((p) => p[1]); }
    has(name) { return this._list.some((p) => p[0] === name); }
    set(name, value) {
      const index = this._list.findIndex((p) => p[0] === name);
      if (index < 0) { this.append(name, value); return; }
      this._list[index] = [String(name), String(value)];
      this._list = this._list.filter((p, i) => i <= index || p[0] !== name);
    }
    forEach(fn) { for (const p of this._list) fn(p[1], p[0], this); }
    keys() { return this._list.map((p) => p[0])[Symbol.iterator](); }
    values() { return this._list.map((p) => p[1])[Symbol.iterator](); }
    entries() { return this._list.map((p) => [p[0], p[1]])[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
    toString() { return this._list.map((p) => encodeForm(p[0]) + '=' + encodeForm(p[1])).join('&'); }
  }

  function encodeForm(text) {
    return encodeURIComponent(text).replace(/%20/g, '+');
  }

  function decodeForm(text) {
    try {
      return decodeURIComponent(text.replace(/\+/g, ' '));
    } catch (_) {
      return text;
    }
  }

  class URL {
    constructor(input, base) {
      let text = String(input);
      if (base !== undefined && !/^[a-z][a-z0-9+.-]*:/i.test(text)) {
        const b = new URL(base);
        text = text.charAt(0) === '/' ? b.origin + text : b.origin + b.pathname.replace(/[^/]*$/, '') + text;
      }
      const m = /^([a-z][a-z0-9+.-]*:)\/\/(?:([^:@/]*)(?::([^@/]*))?@)?([^/?#:]*|\[[^\]]*\])(?::(\d+))?([^?#]*)(\?[^#]*)?(#.*)?$/i.exec(text);
      if (!m) throw new TypeError('Invalid URL: ' + text);
      this.protocol = m[1].toLowerCase();
      this.username = m[2] || '';
      this.password = m[3] || '';
      this.hostname = m[4].toLowerCase();
      this.port = m[5] || '';
      this.pathname = m[6] || '/';
      this.searchParams = new URLSearchParams(m[7] || '');
      this.hash = m[8] || '';
    }
    get host() { return this.hostname + (this.port ? ':' + this.port : ''); }
    get origin() { return this.protocol + '//' + this.host; }
    get search() { const s = this.searchParams.toString(); return s ? '?' + s : ''; }
    get href() {
      const auth = this.username ? this.username + (this.password ? ':' + this.password : '') + '@' : '';
      return this.protocol + '//' + auth + this.host + this.pathname + this.search + this.hash;
    }
    toString() { return this.href; }
    toJSON() { return this.href; }
  }

  // ------------------------------------------------------------------- crypto

  function uuid() {
    return global.__am_uuid();
  }

  const CryptoJS = (function () {
    function WordArray(bytes) {
      this._bytes = bytes || [];
      this.sigBytes = this._bytes.length;
    }
    WordArray.prototype.toString = function (encoder) {
      return (encoder || Hex).stringify(this);
    };
    WordArray.prototype.concat = function (other) {
      this._bytes = this._bytes.slice(0, this.sigBytes).concat(other._bytes.slice(0, other.sigBytes));
      this.sigBytes = this._bytes.length;
      return this;
    };
    WordArray.prototype.clone = function () {
      return new WordArray(this._bytes.slice(0, this.sigBytes));
    };
    Object.defineProperty(WordArray.prototype, 'words', {
      get: function () {
        const words = [];
        for (let i = 0; i < this.sigBytes; i++) {
          words[i >>> 2] = (words[i >>> 2] | 0) | (this._bytes[i] << (24 - (i % 4) * 8));
        }
        return words;
      },
    });

    function bytesOf(wa) {
      return wa._bytes.slice(0, wa.sigBytes);
    }

    const Hex = {
      stringify: (wa) => bytesToHex(bytesOf(wa)),
      parse: (text) => new WordArray(hexToBytes(String(text))),
    };
    const Utf8 = {
      stringify: (wa) => utf8Decode(bytesOf(wa)),
      parse: (text) => new WordArray(utf8Encode(String(text))),
    };
    const Latin1 = {
      stringify: (wa) => bytesOf(wa).map((b) => String.fromCharCode(b)).join(''),
      parse: (text) => {
        const s = String(text);
        const bytes = [];
        for (let i = 0; i < s.length; i++) bytes.push(s.charCodeAt(i) & 0xff);
        return new WordArray(bytes);
      },
    };
    const Base64 = {
      stringify: (wa) => bytesToBase64(bytesOf(wa)),
      parse: (text) => new WordArray(base64ToBytes(text)),
    };
    const Base64url = {
      stringify: (wa) => bytesToBase64(bytesOf(wa)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, ''),
      parse: (text) => new WordArray(base64ToBytes(text)),
    };

    function toWordArray(input) {
      if (input instanceof WordArray) return input;
      return Utf8.parse(input === undefined || input === null ? '' : String(input));
    }

    function digest(alg) {
      return function (message) {
        return new WordArray(hexToBytes(global.__am_digest(alg, bytesToHex(bytesOf(toWordArray(message))))));
      };
    }

    function hmac(alg) {
      return function (message, key) {
        const keyHex = bytesToHex(bytesOf(toWordArray(key)));
        const dataHex = bytesToHex(bytesOf(toWordArray(message)));
        return new WordArray(hexToBytes(global.__am_hmac(alg, keyHex, dataHex)));
      };
    }

    function create(words, sigBytes) {
      if (words instanceof Uint8Array || words instanceof ArrayBuffer) {
        return new WordArray(Array.from(new Uint8Array(words)));
      }
      const list = words || [];
      const size = sigBytes === undefined ? list.length * 4 : sigBytes;
      const bytes = [];
      for (let i = 0; i < size; i++) bytes.push((list[i >>> 2] >>> (24 - (i % 4) * 8)) & 0xff);
      return new WordArray(bytes);
    }

    return {
      MD5: digest('md5'),
      SHA1: digest('sha1'),
      SHA224: digest('sha224'),
      SHA256: digest('sha256'),
      SHA384: digest('sha384'),
      SHA512: digest('sha512'),
      HmacMD5: hmac('md5'),
      HmacSHA1: hmac('sha1'),
      HmacSHA224: hmac('sha224'),
      HmacSHA256: hmac('sha256'),
      HmacSHA384: hmac('sha384'),
      HmacSHA512: hmac('sha512'),
      enc: { Hex: Hex, Utf8: Utf8, Latin1: Latin1, Base64: Base64, Base64url: Base64url },
      // Keys and nonces come from here, so from the OS's secure source, not Math.random.
      lib: { WordArray: { create: create, random: (n) => Hex.parse(global.__am_random_hex(Number(n))) } },
    };
  })();

  function requireModule(name) {
    if (name === 'crypto-js') return CryptoJS;
    if (name === 'uuid') return { v4: uuid };
    throw new Error('module "' + name + '" is not available in api-man scripts');
  }

  // ------------------------------------------------------------------- expect

  class AssertionError extends Error {
    constructor(msg) {
      super(msg);
      this.name = 'AssertionError';
    }
  }

  function deepEqual(a, b) {
    if (Object.is(a, b)) return true;
    if (typeof a !== 'object' || typeof b !== 'object' || a === null || b === null) return false;
    if (Array.isArray(a) !== Array.isArray(b)) return false;
    if (a instanceof Date && b instanceof Date) return a.getTime() === b.getTime();
    if (a instanceof RegExp && b instanceof RegExp) return String(a) === String(b);
    const aKeys = Object.keys(a);
    const bKeys = Object.keys(b);
    if (aKeys.length !== bKeys.length) return false;
    return aKeys.every((key) => hasOwn(b, key) && deepEqual(a[key], b[key]));
  }

  function typeOf(value) {
    if (value === null) return 'null';
    if (Array.isArray(value)) return 'array';
    if (value instanceof RegExp) return 'regexp';
    if (value instanceof Date) return 'date';
    if (value instanceof Error) return 'error';
    if (typeof Promise !== 'undefined' && value instanceof Promise) return 'promise';
    if (value instanceof Map) return 'map';
    if (value instanceof Set) return 'set';
    return typeof value;
  }

  function sizeOf(value) {
    if (value === null || value === undefined) return undefined;
    if (value instanceof Map || value instanceof Set) return value.size;
    return value.length;
  }

  function pathGet(obj, path) {
    const parts = String(path).replace(/\[(\w+)\]/g, '.$1').split('.').filter(Boolean);
    let current = obj;
    for (const part of parts) {
      if (current === null || current === undefined || !(typeof current === 'object' || typeof current === 'function') || !(part in Object(current))) {
        return { has: false, value: undefined };
      }
      current = current[part];
    }
    return { has: true, value: current };
  }

  /** Wraps `fn` so it is callable and also continues the chain from `self`. */
  function chainable(self, fn) {
    const f = function () {
      return fn.apply(self, arguments);
    };
    Object.setPrototypeOf(f, self);
    return f;
  }

  class Assertion {
    constructor(subject, flags) {
      this._obj = subject;
      this._not = false;
      this._deep = false;
      this._any = false;
      this._contains = false;
      this._own = false;
      this._nested = false;
      this._length = false;
      this._msg = flags && flags.message;
    }

    _assert(passed, msg) {
      if (passed === this._not) {
        const prefix = this._msg ? this._msg + ': ' : '';
        throw new AssertionError(
          prefix + (this._not ? 'expected ' + show(this._obj) + ' not ' + msg : 'expected ' + show(this._obj) + ' ' + msg)
        );
      }
      return this;
    }

    _subject() {
      return this._length ? sizeOf(this._obj) : this._obj;
    }

    _same(a, b) {
      return this._deep ? deepEqual(a, b) : a === b || (a !== a && b !== b);
    }

    // Language chains: they read well and change nothing.
    get to() { return this; }
    get be() { return this; }
    get been() { return this; }
    get is() { return this; }
    get that() { return this; }
    get which() { return this; }
    get and() { return this; }
    get has() { return this; }
    get have() { return this; }
    get with() { return this; }
    get at() { return this; }
    get of() { return this; }
    get same() { return this; }
    get does() { return this; }
    get still() { return this; }
    get but() { return this; }
    get also() { return this; }

    // Flags.
    get not() { this._not = !this._not; return this; }
    get deep() { this._deep = true; return this; }
    get any() { this._any = true; return this; }
    get all() { this._any = false; return this; }
    get own() { this._own = true; return this; }
    get nested() { this._nested = true; return this; }

    get a() { return chainable(this, this._type); }
    get an() { return chainable(this, this._type); }
    get include() { this._contains = true; return chainable(this, this._include); }
    get includes() { this._contains = true; return chainable(this, this._include); }
    get contain() { this._contains = true; return chainable(this, this._include); }
    get contains() { this._contains = true; return chainable(this, this._include); }
    get length() { this._length = true; return chainable(this, this.lengthOf); }

    _type(type) {
      const want = String(type).toLowerCase();
      const article = /^[aeiou]/.test(want) ? 'an ' : 'a ';
      return this._assert(typeOf(this._obj) === want, 'to be ' + article + want);
    }

    _include(needle) {
      const obj = this._obj;
      if (typeof obj === 'string') return this._assert(obj.indexOf(String(needle)) >= 0, 'to include ' + show(needle));
      if (Array.isArray(obj)) return this._assert(obj.some((item) => deepEqual(item, needle)), 'to include ' + show(needle));
      if (obj instanceof Set) return this._assert(Array.from(obj).some((item) => deepEqual(item, needle)), 'to include ' + show(needle));
      if (obj && typeof obj === 'object' && needle && typeof needle === 'object') {
        const ok = Object.keys(needle).every((k) => hasOwn(obj, k) && deepEqual(obj[k], needle[k]));
        return this._assert(ok, 'to include ' + show(needle));
      }
      if (obj && typeof obj === 'object') return this._assert(hasOwn(obj, needle), 'to include ' + show(needle));
      return this._assert(false, 'to include ' + show(needle) + ' (not a string, array, or object)');
    }

    equal(expected) {
      const actual = this._subject();
      return this._assert(this._same(actual, expected), (this._deep ? 'to deeply equal ' : 'to equal ') + show(expected));
    }
    equals(expected) { return this.equal(expected); }
    eq(expected) { return this.equal(expected); }
    eql(expected) {
      return this._assert(deepEqual(this._subject(), expected), 'to deeply equal ' + show(expected));
    }
    eqls(expected) { return this.eql(expected); }

    above(n) { return this._assert(Number(this._subject()) > n, (this._length ? 'to have length above ' : 'to be above ') + n); }
    gt(n) { return this.above(n); }
    greaterThan(n) { return this.above(n); }
    below(n) { return this._assert(Number(this._subject()) < n, (this._length ? 'to have length below ' : 'to be below ') + n); }
    lt(n) { return this.below(n); }
    lessThan(n) { return this.below(n); }
    least(n) { return this._assert(Number(this._subject()) >= n, 'to be at least ' + n); }
    gte(n) { return this.least(n); }
    greaterThanOrEqual(n) { return this.least(n); }
    most(n) { return this._assert(Number(this._subject()) <= n, 'to be at most ' + n); }
    lte(n) { return this.most(n); }
    lessThanOrEqual(n) { return this.most(n); }
    within(lo, hi) {
      const v = Number(this._subject());
      return this._assert(v >= lo && v <= hi, 'to be within ' + lo + '..' + hi);
    }
    closeTo(expected, delta) {
      return this._assert(Math.abs(Number(this._obj) - expected) <= delta, 'to be close to ' + expected + ' +/- ' + delta);
    }
    approximately(expected, delta) { return this.closeTo(expected, delta); }

    oneOf(list) {
      return this._assert(Array.isArray(list) && list.some((item) => deepEqual(this._obj, item)), 'to be one of ' + show(list));
    }

    match(re) {
      const pattern = re instanceof RegExp ? re : new RegExp(re);
      return this._assert(pattern.test(String(this._obj)), 'to match ' + pattern);
    }
    matches(re) { return this.match(re); }

    string(sub) {
      return this._assert(typeof this._obj === 'string' && this._obj.indexOf(sub) >= 0, 'to contain ' + show(sub));
    }

    property(name, value) {
      const obj = this._obj;
      let has, got;
      if (this._nested) {
        const hit = pathGet(obj, name);
        has = hit.has;
        got = hit.value;
      } else if (this._own) {
        has = hasOwn(obj, name);
        got = has ? obj[name] : undefined;
      } else {
        has = obj !== null && obj !== undefined && name in Object(obj);
        got = has ? obj[name] : undefined;
      }
      const label = (this._nested ? 'nested ' : this._own ? 'own ' : '') + 'property ' + show(name);
      if (arguments.length > 1) {
        this._assert(has && (this._deep ? deepEqual(got, value) : deepEqual(got, value)), 'to have ' + label + ' of ' + show(value));
      } else {
        this._assert(has, 'to have ' + label);
      }
      // chai narrows the subject to the property, so `.and.equal(v)` tests the
      // value rather than the object it came from. A negated assertion has no
      // value to narrow to, so it keeps the original subject.
      return this._not ? this : new Assertion(got, { message: this._msg });
    }
    ownProperty(name, value) {
      this._own = true;
      return arguments.length > 1 ? this.property(name, value) : this.property(name);
    }
    haveOwnProperty(name, value) {
      return arguments.length > 1 ? this.ownProperty(name, value) : this.ownProperty(name);
    }
    nestedProperty(name, value) {
      this._nested = true;
      return arguments.length > 1 ? this.property(name, value) : this.property(name);
    }

    lengthOf(n) {
      const size = sizeOf(this._obj);
      return this._assert(size === n, 'to have length ' + n + ' (got ' + show(size) + ')');
    }

    instanceOf(ctor) {
      const ok = typeof ctor === 'function' && this._obj instanceof ctor;
      return this._assert(ok, 'to be an instance of ' + ((ctor && ctor.name) || 'the given constructor'));
    }
    instanceof(ctor) { return this.instanceOf(ctor); }

    keys() {
      let wanted = Array.prototype.slice.call(arguments);
      if (wanted.length === 1 && Array.isArray(wanted[0])) wanted = wanted[0];
      else if (wanted.length === 1 && wanted[0] && typeof wanted[0] === 'object') wanted = Object.keys(wanted[0]);
      wanted = wanted.map(String);
      const actual = this._obj && typeof this._obj === 'object' ? Object.keys(this._obj) : [];
      let ok;
      if (this._any) ok = wanted.some((k) => actual.indexOf(k) >= 0);
      else if (this._contains) ok = wanted.every((k) => actual.indexOf(k) >= 0);
      else ok = wanted.length === actual.length && wanted.every((k) => actual.indexOf(k) >= 0);
      return this._assert(ok, 'to have ' + (this._any ? 'any of ' : this._contains ? '' : 'exactly ') + 'keys ' + show(wanted));
    }
    key() { return this.keys.apply(this, arguments); }

    members(list) {
      const actual = Array.isArray(this._obj) ? this._obj : [];
      const contains = (arr, item) => arr.some((x) => deepEqual(x, item));
      let ok;
      if (this._contains) ok = list.every((item) => contains(actual, item));
      else ok = actual.length === list.length && list.every((item) => contains(actual, item)) && actual.every((item) => contains(list, item));
      return this._assert(ok, 'to have ' + (this._contains ? 'a superset of ' : 'the same members as ') + show(list));
    }

    satisfy(fn) {
      return this._assert(Boolean(fn(this._obj)), 'to satisfy ' + (fn.name || 'the given function'));
    }
    satisfies(fn) { return this.satisfy(fn); }

    throw(expected) {
      let threw = false, err;
      try {
        this._obj();
      } catch (e) {
        threw = true;
        err = e;
      }
      let ok = threw;
      if (threw && expected !== undefined) {
        if (expected instanceof RegExp) ok = expected.test(message(err));
        else if (typeof expected === 'string') ok = message(err).indexOf(expected) >= 0;
        else if (typeof expected === 'function') ok = err instanceof expected;
      }
      return this._assert(ok, 'to throw' + (expected !== undefined ? ' ' + show(expected) : ''));
    }
    throws(expected) { return this.throw(expected); }
    Throw(expected) { return this.throw(expected); }

    get ok() { return this._assert(Boolean(this._obj), 'to be truthy'); }
    get true() { return this._assert(this._obj === true, 'to be true'); }
    get false() { return this._assert(this._obj === false, 'to be false'); }
    get null() { return this._assert(this._obj === null, 'to be null'); }
    get undefined() { return this._assert(this._obj === undefined, 'to be undefined'); }
    get NaN() { return this._assert(typeof this._obj === 'number' && this._obj !== this._obj, 'to be NaN'); }
    get exist() { return this._assert(this._obj !== null && this._obj !== undefined, 'to exist'); }
    get exists() { return this.exist; }
    get finite() { return this._assert(Number.isFinite(this._obj), 'to be finite'); }
    get empty() {
      const obj = this._obj;
      let size;
      if (typeof obj === 'string' || Array.isArray(obj)) size = obj.length;
      else if (obj instanceof Map || obj instanceof Set) size = obj.size;
      else size = Object.keys(obj === null || obj === undefined ? {} : obj).length;
      return this._assert(size === 0, 'to be empty');
    }
  }

  function expect(subject, msg) {
    return new Assertion(subject, { message: msg });
  }
  expect.fail = function (msg) {
    throw new AssertionError(msg === undefined ? 'expect.fail()' : String(msg));
  };

  // -------------------------------------------------------------- variables

  function scopeValue(scope, name) {
    return hasOwn(scope, name) ? scope[name] : undefined;
  }

  /** Reads `name` honouring this run's changes, then the given scope order. */
  function readVar(name, order) {
    const key = String(name);
    if (state.vars.has(key)) {
      const v = state.vars.get(key);
      return v === null ? undefined : v;
    }
    for (const scope of order) {
      const v = scopeValue(scope, key);
      if (v !== undefined) return v;
    }
    return undefined;
  }

  const S = CTX.scopes;
  const ORDER = {
    environment: [S.runtime, S.environment, S.collection],
    collectionVariables: [S.runtime, S.collection, S.environment],
    globals: [S.runtime, S.environment, S.collection],
    variables: [S.runtime, S.environment, S.collection],
  };
  const VISIBLE = {
    environment: [S.environment, S.runtime],
    collectionVariables: [S.collection, S.runtime],
    globals: [S.runtime],
    variables: [S.collection, S.environment, S.runtime],
  };

  function setVar(name, value) {
    state.vars.set(String(name), typeof value === 'string' ? value : String(value));
  }

  function unsetVar(name) {
    state.vars.set(String(name), null);
  }

  function visibleObject(kind) {
    const out = {};
    for (const scope of VISIBLE[kind]) Object.assign(out, scope);
    for (const [k, v] of state.vars) {
      if (v === null) delete out[k];
      else out[k] = v;
    }
    return out;
  }

  const DYNAMIC = {
    $guid: uuid,
    $randomUUID: uuid,
    $timestamp: () => String(Math.floor(Date.now() / 1000)),
    $isoTimestamp: () => new Date().toISOString(),
    $randomInt: () => String(Math.floor(Math.random() * 1000)),
    $randomBoolean: () => String(Math.random() < 0.5),
    $randomAlphaNumeric: () => 'abcdefghijklmnopqrstuvwxyz0123456789'[Math.floor(Math.random() * 36)],
  };

  function replaceIn(text, order) {
    if (typeof text !== 'string') return text;
    let out = text;
    for (let pass = 0; pass < 5; pass++) {
      let changed = false;
      out = out.replace(/\{\{\s*([^{}]+?)\s*\}\}/g, (whole, raw) => {
        const name = raw.trim();
        if (DYNAMIC[name]) {
          changed = true;
          return DYNAMIC[name]();
        }
        const v = readVar(name, order);
        if (v === undefined) return whole;
        changed = true;
        return v;
      });
      if (!changed) break;
    }
    return out;
  }

  function varStore(kind) {
    const order = ORDER[kind];
    return {
      get: (name) => readVar(name, order),
      set: (name, value) => setVar(name, value),
      has: (name) => readVar(name, order) !== undefined,
      unset: (name) => unsetVar(name),
      clear: () => {
        for (const key of Object.keys(visibleObject(kind))) unsetVar(key);
      },
      toObject: () => visibleObject(kind),
      toJSON: () => visibleObject(kind),
      replaceIn: (text) => replaceIn(text, order),
    };
  }

  // ---------------------------------------------------------------- headers

  /** A Postman-style header list over `[name, value]` pairs. */
  function headerList(pairs, onChange) {
    const list = pairs.map((p) => ({ key: p[0], value: p[1] }));
    const find = (name) => list.filter((h) => h.key.toLowerCase() === String(name).toLowerCase());

    function normalize(header, value) {
      if (typeof header === 'string' && value !== undefined) return { key: header, value: String(value) };
      if (typeof header === 'string') {
        const colon = header.indexOf(':');
        if (colon < 0) return { key: header.trim(), value: '' };
        return { key: header.slice(0, colon).trim(), value: header.slice(colon + 1).trim() };
      }
      if (header && typeof header === 'object') {
        const key = header.key !== undefined ? header.key : header.name;
        return { key: String(key), value: header.value === undefined ? '' : String(header.value) };
      }
      throw new TypeError('A header needs a key and a value');
    }

    const api = {
      get: (name) => {
        const hits = find(name);
        return hits.length ? hits.map((h) => h.value).join(', ') : undefined;
      },
      has: (name, value) => {
        const hits = find(name);
        return value === undefined ? hits.length > 0 : hits.some((h) => h.value === value);
      },
      one: (name) => {
        const hit = find(name)[0];
        return hit ? { key: hit.key, value: hit.value } : undefined;
      },
      all: () => list.map((h) => ({ key: h.key, value: h.value })),
      count: () => list.length,
      each: (fn) => list.forEach((h) => fn({ key: h.key, value: h.value })),
      map: (fn) => list.map((h) => fn({ key: h.key, value: h.value })),
      filter: (fn) => list.filter((h) => fn({ key: h.key, value: h.value })).map((h) => ({ key: h.key, value: h.value })),
      toObject: () => {
        const out = {};
        for (const h of list) out[h.key] = h.value;
        return out;
      },
      toJSON: () => list.map((h) => ({ key: h.key, value: h.value })),
      toString: () => list.map((h) => h.key + ': ' + h.value).join('\n'),
    };
    Object.defineProperty(api, 'members', { get: () => api.all() });

    if (onChange) {
      const upsert = (header, value) => {
        const h = normalize(header, value);
        const existing = find(h.key);
        if (existing.length) {
          existing[0].value = h.value;
          existing[0].key = h.key;
          for (let i = 1; i < existing.length; i++) list.splice(list.indexOf(existing[i]), 1);
        } else {
          list.push(h);
        }
        onChange({ op: 'upsert', name: h.key, value: h.value });
      };
      api.add = upsert;
      api.upsert = upsert;
      api.append = upsert;
      api.remove = (name) => {
        const key = typeof name === 'object' && name ? name.key || name.name : String(name);
        for (const h of find(key)) list.splice(list.indexOf(h), 1);
        onChange({ op: 'remove', name: key });
      };
      api.delete = api.remove;
    }
    return api;
  }

  function splitQuery(qs) {
    return qs.split('&').filter(Boolean).map((p) => {
      const eq = p.indexOf('=');
      return eq < 0 ? { key: p, value: null } : { key: p.slice(0, eq), value: p.slice(eq + 1) };
    });
  }

  function queryPairOf(param, value) {
    if (typeof param === 'string' && value !== undefined) return { key: param, value: value === null ? null : String(value) };
    if (typeof param === 'string') return splitQuery(param)[0] || { key: '', value: null };
    if (param && typeof param === 'object') return { key: String(param.key), value: param.value == null ? null : String(param.value) };
    throw new TypeError('A query parameter needs a key');
  }

  /**
   * A URL as Postman's Url object. Its query can be changed through `query`,
   * `addQueryParams`, and `removeQueryParams`, and the whole URL through
   * `update`; `toString()` always reflects the changes. `params` are rows
   * from the request's Params table, appended to the URL's own query.
   */
  function urlObject(raw, params) {
    let base = '';
    let hash = '';
    let list = [];
    function set(text) {
      text = String(text || '');
      const at = text.indexOf('#');
      hash = at < 0 ? '' : text.slice(at);
      if (at >= 0) text = text.slice(0, at);
      const cut = text.indexOf('?');
      base = cut < 0 ? text : text.slice(0, cut);
      list = cut < 0 ? [] : splitQuery(text.slice(cut + 1));
    }
    set(raw);
    for (const p of params || []) list.push({ key: p[0], value: p[1] === undefined ? null : p[1] });

    const queryString = () => list.map((q) => (q.value === null ? q.key : q.key + '=' + q.value)).join('&');
    const full = () => {
      const qs = queryString();
      return base + (qs ? '?' + qs : '') + hash;
    };
    const parts = () => /^(?:([a-z][a-z0-9+.-]*):\/\/)?([^/?#]*)([^?#]*)/i.exec(base) || [];
    const matching = (key) => list.filter((q) => q.key === key);
    const removeKeys = (keys) => {
      list = list.filter((q) => keys.indexOf(q.key) < 0);
    };

    const query = {
      get: (key) => {
        const hit = matching(String(key))[0];
        return hit ? hit.value : undefined;
      },
      has: (key) => matching(String(key)).length > 0,
      all: () => list.map((q) => ({ key: q.key, value: q.value })),
      count: () => list.length,
      each: (fn) => list.forEach((q) => fn({ key: q.key, value: q.value })),
      map: (fn) => list.map((q) => fn({ key: q.key, value: q.value })),
      filter: (fn) => list.filter((q) => fn({ key: q.key, value: q.value })).map((q) => ({ key: q.key, value: q.value })),
      toObject: () => {
        const out = {};
        for (const q of list) out[q.key] = q.value;
        return out;
      },
      add: (param, value) => {
        list.push(queryPairOf(param, value));
      },
      upsert: (param, value) => {
        const q = queryPairOf(param, value);
        const hits = matching(q.key);
        if (hits.length) {
          hits[0].value = q.value;
          for (let i = 1; i < hits.length; i++) list.splice(list.indexOf(hits[i]), 1);
        } else {
          list.push(q);
        }
      },
      remove: (param) => removeKeys([typeof param === 'object' && param ? String(param.key) : String(param)]),
      clear: () => {
        list = [];
      },
      toString: queryString,
      toJSON: () => list.map((q) => ({ key: q.key, value: q.value })),
    };
    query.append = query.add;
    query.delete = query.remove;
    Object.defineProperty(query, 'members', { get: () => query.all() });

    const url = {
      query: query,
      update: (text) => set(text),
      addQueryParams: (params) => {
        if (typeof params === 'string') list.push(...splitQuery(params));
        else for (const p of [].concat(params || [])) list.push(queryPairOf(p));
      },
      removeQueryParams: (params) => {
        const keys = typeof params === 'string' ? [params] : [].concat(params || []).map((p) => (typeof p === 'object' && p ? String(p.key) : String(p)));
        removeKeys(keys);
      },
      toString: full,
      toJSON: full,
      getHost: () => (parts()[2] || '').split(':')[0],
      getPath: () => parts()[3] || '/',
      getQueryString: queryString,
      getRaw: full,
    };
    Object.defineProperties(url, {
      raw: { get: full, enumerable: true },
      protocol: { get: () => parts()[1] || '', enumerable: true },
      host: { get: () => (parts()[2] || '').split(':')[0].split('.').filter(Boolean), enumerable: true },
      port: { get: () => ((parts()[2] || '').indexOf(':') >= 0 ? parts()[2].split(':')[1] : ''), enumerable: true },
      path: { get: () => (parts()[3] || '').split('/').filter(Boolean), enumerable: true },
    });
    return url;
  }

  // ---------------------------------------------------------------- request

  function requestApi() {
    if (IS_PRE && CTX.request) {
      const r = CTX.request;
      const headers = headerList(r.headers, (op) => state.headerOps.push(op));
      const bodyMode = { json: 'raw', text: 'raw', xml: 'raw', form: 'formdata', urlencoded: 'urlencoded', graphql: 'graphql', binary: 'file' }[r.body.type];
      const body = {
        mode: bodyMode,
        raw: r.body.text,
        urlencoded: r.body.fields.map((f) => ({ key: f[0], value: f[1] })),
        formdata: r.body.fields.map((f) => ({ key: f[0], value: f[1] })),
        graphql: bodyMode === 'graphql' ? { query: r.body.text, variables: r.body.variables } : undefined,
        update: function (next) {
          if (typeof next === 'string') this.raw = next;
          else if (next && typeof next === 'object' && next.raw !== undefined) this.raw = typeof next.raw === 'string' ? next.raw : JSON.stringify(next.raw);
          else throw new TypeError('pm.request.body.update takes the new raw text, or { mode: "raw", raw }');
        },
        toString: function () {
          return String(this.raw);
        },
        isEmpty: function () {
          return !this.raw && r.body.fields.length === 0;
        },
      };
      const request = {
        id: r.id,
        name: r.name,
        method: r.method,
        url: urlObject(r.url, r.params),
        headers: headers,
        body: body,
        auth: { type: r.auth },
        addQueryParams: (params) => request.url.addQueryParams(params),
        removeQueryParams: (params) => request.url.removeQueryParams(params),
        toJSON: () => ({ method: request.method, url: String(request.url), header: headers.all() }),
      };
      Object.defineProperty(request, '__am_initial', { value: { method: r.method, url: String(request.url), raw: r.body.text } });
      return request;
    }
    if (CTX.sent) {
      const s = CTX.sent;
      const headers = headerList(s.headers);
      return {
        method: s.method,
        url: urlObject(s.url),
        headers: headers,
        body: s.body === null ? undefined : { mode: 'raw', raw: s.body, toString: () => s.body },
        toJSON: () => ({ method: s.method, url: s.url, header: headers.all() }),
      };
    }
    return undefined;
  }

  // --------------------------------------------------------------- response

  const STATUS_CLASS = (code) => Math.floor(code / 100);

  function responseAssertions(r, headers) {
    function statusIs(expected) {
      if (r.code !== expected) throw new AssertionError('expected status ' + expected + ', got ' + r.code + ' ' + r.status);
      return true;
    }
    function inClass(n, label) {
      if (STATUS_CLASS(r.code) !== n) throw new AssertionError('expected ' + label + ' response, got ' + r.code + ' ' + r.status);
      return true;
    }

    const have = {
      status: (expected) => {
        const ok = typeof expected === 'number' ? r.code === expected : r.status === String(expected);
        if (!ok) throw new AssertionError('expected status ' + expected + ', got ' + r.code + ' ' + r.status);
        return true;
      },
      header: (name, value) => {
        const actual = headers.get(name);
        if (actual === undefined) throw new AssertionError('expected header ' + name + ' to be present');
        if (value !== undefined && actual !== value) {
          throw new AssertionError('expected header ' + name + ' to be ' + value + ', got ' + actual);
        }
        return true;
      },
      body: (expected) => {
        if (expected === undefined) {
          if (r.body === '') throw new AssertionError('expected a response body, got an empty one');
        } else if (expected instanceof RegExp) {
          if (!expected.test(r.body)) throw new AssertionError('expected the response body to match ' + expected);
        } else if (typeof expected === 'object') {
          let parsed;
          try {
            parsed = JSON.parse(r.body);
          } catch (_) {
            throw new AssertionError('expected the response body to be JSON');
          }
          if (!deepEqual(parsed, expected)) throw new AssertionError('response body did not match ' + show(expected));
        } else if (r.body !== String(expected)) {
          throw new AssertionError('response body did not match');
        }
        return true;
      },
      jsonBody: function (path, value) {
        let parsed;
        try {
          parsed = JSON.parse(r.body);
        } catch (_) {
          throw new AssertionError('expected the response body to be JSON');
        }
        if (path === undefined) return true;
        if (typeof path === 'object') {
          if (!deepEqual(parsed, path)) throw new AssertionError('expected the JSON body to equal ' + show(path));
          return true;
        }
        const hit = pathGet(parsed, path);
        if (!hit.has) throw new AssertionError('expected the JSON body to have ' + path);
        if (arguments.length > 1 && !deepEqual(hit.value, value)) {
          throw new AssertionError('expected ' + path + ' to be ' + show(value) + ', got ' + show(hit.value));
        }
        return true;
      },
      responseTime: {
        below: (ms) => {
          if (!(r.responseTime < ms)) throw new AssertionError('expected response time below ' + ms + ' ms, got ' + r.responseTime);
          return true;
        },
        above: (ms) => {
          if (!(r.responseTime > ms)) throw new AssertionError('expected response time above ' + ms + ' ms, got ' + r.responseTime);
          return true;
        },
      },
    };

    const be = {};
    const getters = {
      ok: () => inClass(2, 'a 2xx'),
      success: () => inClass(2, 'a 2xx'),
      info: () => inClass(1, 'a 1xx'),
      redirection: () => inClass(3, 'a 3xx'),
      clientError: () => inClass(4, 'a 4xx'),
      serverError: () => inClass(5, 'a 5xx'),
      error: () => {
        if (r.code < 400) throw new AssertionError('expected an error response, got ' + r.code + ' ' + r.status);
        return true;
      },
      accepted: () => statusIs(202),
      badRequest: () => statusIs(400),
      unauthorized: () => statusIs(401),
      unauthorised: () => statusIs(401),
      forbidden: () => statusIs(403),
      notFound: () => statusIs(404),
      rateLimited: () => statusIs(429),
      json: () => {
        try {
          JSON.parse(r.body);
        } catch (_) {
          throw new AssertionError('expected the response body to be JSON');
        }
        return true;
      },
      withBody: () => {
        if (r.body === '') throw new AssertionError('expected a response body, got an empty one');
        return true;
      },
    };
    for (const key of Object.keys(getters)) {
      Object.defineProperty(be, key, { get: getters[key], enumerable: true });
    }

    function negate(source) {
      const out = {};
      for (const key of Object.keys(source)) {
        const descriptor = Object.getOwnPropertyDescriptor(source, key);
        if (descriptor.get) {
          Object.defineProperty(out, key, {
            get: () => {
              try {
                descriptor.get.call(source);
              } catch (_) {
                return true;
              }
              throw new AssertionError('expected the response not to be ' + key);
            },
            enumerable: true,
          });
        } else if (typeof source[key] === 'function') {
          out[key] = function () {
            try {
              source[key].apply(source, arguments);
            } catch (_) {
              return true;
            }
            throw new AssertionError('expected the response not to have ' + key);
          };
        }
      }
      return out;
    }

    const to = { have: have, be: be };
    Object.defineProperty(to, 'not', { get: () => ({ have: negate(have), be: negate(be) }) });
    Object.defineProperty(be, 'not', { get: () => negate(be) });
    Object.defineProperty(have, 'not', { get: () => negate(have) });
    return to;
  }

  function responseApi(r) {
    if (!r) return undefined;
    const headers = headerList(r.headers);
    const api = {
      code: r.code,
      status: r.status,
      responseTime: r.responseTime,
      responseSize: r.responseSize,
      headers: headers,
      text: () => r.body,
      json: () => {
        try {
          return JSON.parse(r.body);
        } catch (err) {
          throw new Error('Response body is not JSON: ' + message(err));
        }
      },
      reason: () => r.status,
      size: () => ({ body: r.responseSize, header: 0, total: r.responseSize }),
      toJSON: () => ({ code: r.code, status: r.status, header: headers.all(), body: r.body, responseTime: r.responseTime }),
    };
    api.to = responseAssertions(r, headers);
    return api;
  }

  // ------------------------------------------------------------ sendRequest

  function normalizeHeaders(header) {
    const out = [];
    if (Array.isArray(header)) {
      for (const h of header) {
        if (!h || h.disabled) continue;
        if (typeof h === 'string') {
          const colon = h.indexOf(':');
          if (colon > 0) out.push([h.slice(0, colon).trim(), h.slice(colon + 1).trim()]);
        } else {
          out.push([String(h.key !== undefined ? h.key : h.name), String(h.value === undefined ? '' : h.value)]);
        }
      }
    } else if (typeof header === 'string') {
      for (const line of header.split('\n')) {
        const colon = line.indexOf(':');
        if (colon > 0) out.push([line.slice(0, colon).trim(), line.slice(colon + 1).trim()]);
      }
    } else if (header && typeof header === 'object') {
      for (const key of Object.keys(header)) out.push([key, String(header[key])]);
    }
    return out;
  }

  function normalizeSend(options) {
    const opts = typeof options === 'string' ? { url: options } : options || {};
    const order = ORDER.variables;
    const url = replaceIn(String(opts.url && opts.url.toString ? opts.url.toString() : opts.url || ''), order);
    const headers = normalizeHeaders(opts.header || opts.headers).map((h) => [h[0], replaceIn(h[1], order)]);
    const hasHeader = (name) => headers.some((h) => h[0].toLowerCase() === name);
    let body = null;
    const b = opts.body;
    if (typeof b === 'string') {
      body = b;
    } else if (b && typeof b === 'object') {
      const mode = b.mode || 'raw';
      if (mode === 'raw') {
        body = typeof b.raw === 'string' ? b.raw : JSON.stringify(b.raw);
        const language = b.options && b.options.raw && b.options.raw.language;
        if ((language === 'json' || typeof b.raw === 'object') && !hasHeader('content-type')) headers.push(['Content-Type', 'application/json']);
      } else if (mode === 'urlencoded') {
        const rows = Array.isArray(b.urlencoded) ? b.urlencoded : Object.keys(b.urlencoded || {}).map((k) => ({ key: k, value: b.urlencoded[k] }));
        body = rows.filter((r) => !r.disabled).map((r) => encodeForm(String(r.key)) + '=' + encodeForm(String(r.value === undefined ? '' : r.value))).join('&');
        if (!hasHeader('content-type')) headers.push(['Content-Type', 'application/x-www-form-urlencoded']);
      } else if (mode === 'formdata') {
        const boundary = '----apiman' + Math.random().toString(16).slice(2);
        const rows = Array.isArray(b.formdata) ? b.formdata : [];
        body = rows.filter((r) => !r.disabled).map((r) =>
          '--' + boundary + '\r\nContent-Disposition: form-data; name="' + r.key + '"\r\n\r\n' + (r.value === undefined ? '' : r.value) + '\r\n'
        ).join('') + '--' + boundary + '--\r\n';
        if (!hasHeader('content-type')) headers.push(['Content-Type', 'multipart/form-data; boundary=' + boundary]);
      } else if (mode === 'graphql') {
        const g = b.graphql || {};
        let variables = g.variables;
        if (typeof variables === 'string') {
          try {
            variables = JSON.parse(variables);
          } catch (_) {
            // Leave as text; the server will say what is wrong with it.
          }
        }
        body = JSON.stringify(variables === undefined ? { query: g.query || '' } : { query: g.query || '', variables: variables });
        if (!hasHeader('content-type')) headers.push(['Content-Type', 'application/json']);
      }
    }
    if (body !== null) body = replaceIn(body, order);
    return { method: String(opts.method || 'GET').toUpperCase(), url: url, headers: headers, body: body };
  }

  function sendRequest(options, callback) {
    const promise = new Promise((resolve, reject) => {
      const deliver = (err, res) => {
        if (typeof callback === 'function') {
          try {
            callback(err, res);
          } catch (e) {
            recordError(e);
          }
          resolve(res);
        } else if (err) {
          reject(err);
        } else {
          resolve(res);
        }
      };
      if (!CTX.hasSend) {
        deliver(new Error('pm.sendRequest is not available here'), null);
        return;
      }
      let normalized;
      try {
        normalized = normalizeSend(options);
      } catch (e) {
        deliver(e, null);
        return;
      }
      if (state.sends.size >= SENDS_WAITING) {
        deliver(new Error('pm.sendRequest: ' + SENDS_WAITING + ' requests are already waiting to be sent; wait for some to finish first'), null);
        return;
      }
      const id = ++state.sendSeq;
      state.sends.set(id, deliver);
      global.__am_send_queue(id, JSON.stringify(normalized));
    });
    // A callback-style caller never looks at the promise; keep a rejection
    // there from being reported as unhandled.
    if (typeof callback === 'function') promise.catch(() => {});
    return promise;
  }

  // ------------------------------------------------------------------- timers

  // Each timer is due at a real time; the host sleeps until the earliest
  // one (see __am_next_timer). Equal times run in the order they were set.
  function addTimer(fn, ms, args, every) {
    let delay = Math.max(0, Number(ms) || 0);
    // As in Node (and so Postman): a delay past 2**31-1 ms, Infinity
    // included, can't be kept and becomes 1 ms.
    if (delay > 2147483647) delay = 1;
    const id = ++state.timerSeq;
    state.timers.push({ id: id, seq: id, due: Date.now() + delay, delay: delay, every: every, fn: fn, args: args });
    return id;
  }

  function setTimeoutShim(fn, ms) {
    return addTimer(fn, ms, Array.prototype.slice.call(arguments, 2), false);
  }

  function setIntervalShim(fn, ms) {
    return addTimer(fn, ms, Array.prototype.slice.call(arguments, 2), true);
  }

  function clearTimeoutShim(id) {
    state.timers = state.timers.filter((t) => t.id !== id);
  }

  function earliestTimer() {
    let next = -1;
    for (let i = 0; i < state.timers.length; i++) {
      const t = state.timers[i];
      if (next < 0 || t.due < state.timers[next].due || (t.due === state.timers[next].due && t.seq < state.timers[next].seq)) next = i;
    }
    return next;
  }

  // ------------------------------------------------------------------- pm.*

  function test(name, fn) {
    if (typeof fn !== 'function') return;
    const entry = { name: String(name), passed: true, error: null };
    state.tests.push(entry);
    const fail = (err) => {
      entry.passed = false;
      entry.error = message(err);
    };
    try {
      const result = fn();
      if (result && typeof result.then === 'function') {
        result.then(() => {}, fail);
      }
    } catch (err) {
      fail(err);
    }
  }
  test.skip = function () {};

  const iterationData = {
    get: () => undefined,
    has: () => false,
    toObject: () => ({}),
    toJSON: () => ({}),
    unset: () => {},
    replaceIn: (text) => text,
  };

  function setNextRequest(name) {
    state.next = name === null || name === undefined ? { stop: true } : { name: String(name) };
  }

  const pm = {
    test: test,
    expect: expect,
    environment: varStore('environment'),
    collectionVariables: varStore('collectionVariables'),
    globals: varStore('globals'),
    variables: varStore('variables'),
    iterationData: iterationData,
    info: {
      eventName: CTX.event,
      requestName: CTX.info.requestName,
      requestId: CTX.info.requestId,
      iteration: CTX.info.iteration,
      iterationCount: CTX.info.iterationCount,
    },
    request: requestApi(),
    response: responseApi(CTX.response),
    sendRequest: sendRequest,
    execution: {
      setNextRequest: setNextRequest,
      skipRequest: () => {
        if (IS_PRE) state.skip = true;
      },
      location: [CTX.info.requestName],
    },
    require: requireModule,
  };

  // Legacy Postman sandbox globals.
  const legacyTests = {};
  const r = CTX.response;
  const legacy = {
    setNextRequest: setNextRequest,
    getEnvironmentVariable: (name) => readVar(name, ORDER.environment),
    setEnvironmentVariable: (name, value) => setVar(name, value),
    clearEnvironmentVariable: (name) => unsetVar(name),
    getGlobalVariable: (name) => readVar(name, ORDER.globals),
    setGlobalVariable: (name, value) => setVar(name, value),
    clearGlobalVariable: (name) => unsetVar(name),
    getResponseHeader: (name) => (pm.response ? pm.response.headers.get(name) : undefined),
  };

  const exposed = {
    pm: pm,
    am: pm,
    expect: expect,
    res: pm.response,
    req: pm.request,
    console: consoleApi,
    require: requireModule,
    CryptoJS: CryptoJS,
    atob: atob,
    btoa: btoa,
    TextEncoder: TextEncoder,
    TextDecoder: TextDecoder,
    URL: URL,
    URLSearchParams: URLSearchParams,
    crypto: { randomUUID: uuid },
    setTimeout: setTimeoutShim,
    clearTimeout: clearTimeoutShim,
    setInterval: setIntervalShim,
    clearInterval: clearTimeoutShim,
    setImmediate: (fn) => setTimeoutShim(fn, 0),
    postman: legacy,
    tests: legacyTests,
    environment: Object.assign({}, S.environment, S.runtime),
    globals: Object.assign({}, S.runtime),
    data: {},
    iteration: CTX.info.iteration,
    request: pm.request
      ? {
          url: pm.request.url.toString(),
          method: pm.request.method,
          headers: pm.request.headers.toObject(),
          data: pm.request.body ? pm.request.body.raw : undefined,
          name: CTX.info.requestName,
          id: CTX.info.requestId,
        }
      : undefined,
  };
  if (r) {
    exposed.responseBody = r.body;
    exposed.responseCode = { code: r.code, name: r.status, detail: r.status };
    exposed.responseTime = r.responseTime;
    exposed.responseHeaders = pm.response.headers.toObject();
  }
  for (const key of Object.keys(exposed)) {
    Object.defineProperty(global, key, { value: exposed[key], writable: true, configurable: true, enumerable: false });
  }

  // ------------------------------------------------------------ host hooks

  function hide(name, value) {
    Object.defineProperty(global, name, { value: value, writable: false, configurable: true, enumerable: false });
  }

  hide('__am_start', function (promise) {
    promise.then(() => {}, recordError);
  });

  hide('__am_send_done', function (id, json) {
    const deliver = state.sends.get(id);
    state.sends.delete(id);
    if (!deliver) return;
    const outcome = JSON.parse(json);
    if (outcome.ok) deliver(null, responseApi(outcome.response));
    else deliver(new Error(outcome.error), null);
  });

  /** Milliseconds until the next timer is due (0: now), or -1 for none. */
  hide('__am_next_timer', function () {
    const next = earliestTimer();
    if (next < 0) return -1;
    return Math.max(0, state.timers[next].due - Date.now());
  });

  /** Runs the earliest timer; an interval is set again for its next turn. */
  hide('__am_run_timer', function () {
    const next = earliestTimer();
    if (next < 0) return false;
    const timer = state.timers.splice(next, 1)[0];
    if (timer.every) {
      state.timers.push(Object.assign({}, timer, { seq: ++state.timerSeq, due: Date.now() + Math.max(1, timer.delay) }));
    }
    try {
      if (typeof timer.fn === 'function') timer.fn.apply(undefined, timer.args);
    } catch (err) {
      recordError(err);
    }
    return true;
  });

  hide('__am_assert', function (expression) {
    try {
      const value = (0, eval)('(' + expression + '\n)');
      // An expression that returns nothing counts as a pass; it asserted by throwing or not.
      const passed = value === undefined || Boolean(value);
      state.tests.push({ name: expression, passed: passed, error: passed ? null : 'expression is falsy' });
    } catch (err) {
      state.tests.push({ name: expression, passed: false, error: message(err) });
    }
  });

  hide('__am_finish', function () {
    for (const name of Object.keys(legacyTests)) {
      const passed = Boolean(legacyTests[name]);
      state.tests.push({ name: name, passed: passed, error: passed ? null : 'expected a truthy value' });
    }
    const vars = [];
    for (const [k, v] of state.vars) vars.push([k, v]);
    // What a pre-request script changed of pm.request besides headers.
    let edits = null;
    const req = pm.request;
    const initial = req && req.__am_initial;
    if (IS_PRE && initial) {
      const changed = {};
      const method = String(req.method).toUpperCase();
      if (method !== initial.method) changed.method = method;
      const url = String(req.url);
      if (url !== initial.url) changed.url = url;
      const raw = req.body && typeof req.body === 'object' ? req.body.raw : undefined;
      if (raw !== undefined && raw !== null && String(raw) !== initial.raw) changed.body = String(raw);
      if (Object.keys(changed).length) edits = changed;
    }
    if (state.consoleDropped > 0) {
      state.console.push({
        level: 'warn',
        text: '… ' + state.consoleDropped + ' more console lines not kept (a script keeps up to ' + CONSOLE_LINES + ' lines or ' + CONSOLE_CHARS / 1000000 + ' MB)',
      });
      state.consoleDropped = 0;
    }
    // Half a UTF-16 pair (an emoji sliced in two) has no UTF-8 form: the
    // host couldn't read the outcome and lost all of it. U+FFFD instead.
    const LONE = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/g;
    const wellFormed = (key, value) => (typeof value === 'string' ? value.replace(LONE, '\uFFFD') : value);
    return JSON.stringify({
      tests: state.tests,
      console: state.console,
      vars: vars,
      headerOps: state.headerOps,
      next: state.next,
      skip: state.skip,
      error: state.error,
      edits: edits,
    }, wellFormed);
  });
})(globalThis);
