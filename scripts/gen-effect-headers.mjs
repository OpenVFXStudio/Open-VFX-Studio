// Writes conformance/effects/headers.json (`node scripts/gen-effect-headers.mjs`): the effect header cases, with their
// expectations written here by hand from the Rust parser's messages (crates/ovs-project/src/effect_page.rs). Neither
// parser writes them: the Rust test (crates/ovs-project/tests/conformance_effect_header.rs) and the TS test
// (packages/scene/test/effect-header.test.ts) both check the committed file. Add a case here, run this, run both.
import { writeFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const out = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../conformance/effects/headers.json')
const FORM = '<!-- ovs-effect: {"title": "...", "about": "...", "settings": [...]} -->'
const FIRST = `the first line of an effect page is its header: ${FORM}`
const KO = `the effect header's ko is an object: {"title": "...", "about": "...", "labels": {...}}`
const IDENT = 'setting names are 1-40 characters of A-Z a-z 0-9 _ and do not start with a digit'

const glow = {
  title: 'Glow',
  about: 'A soft glow around bright parts.',
  settings: [
    { name: 'strength', kind: 'number', min: 0, max: 1, default: 0.5, step: 0.01, label: 'Strength' },
    { name: 'tint', kind: 'color', default: '#ff8800' },
    { name: 'soft', kind: 'toggle', default: true, label: 'Soft' },
    { name: 'mode', kind: 'choice', options: ['screen', 'add'], default: 'screen' },
  ],
  alpha: true,
  ko: { title: '글로우', about: '밝은 곳 둘레에 부드러운 빛.', labels: { strength: '세기' } },
}
const line = (h) => `<!-- ovs-effect: ${JSON.stringify(h)} -->`
const over = (o) => line({ ...glow, ...o })
const one = (setting, o = {}) => over({ settings: [setting], ko: null, ...o })
const toggle = (name) => ({ name, kind: 'toggle', default: true })
const num = (o) => ({ name: 'amount', kind: 'number', min: 0, max: 1, default: 0, ...o })
const choice = (o) => ({ name: 'mode', kind: 'choice', options: ['a', 'b'], default: 'a', ...o })

/** The header as Rust writes it back: alpha always, ko and i18n only when present (labels always), label/step only when set. */
const written = (h) => {
  const w = { title: h.title, about: h.about, settings: h.settings ?? [], alpha: h.alpha ?? false }
  const one = (l) => ({ title: l.title, about: l.about, labels: l.labels ?? {} })
  if (h.ko) w.ko = one(h.ko)
  if (h.i18n) w.i18n = Object.fromEntries(Object.entries(h.i18n).map(([tag, l]) => [tag, one(l)]))
  return w
}
const flat = (s) => {
  const o = { name: s.name }
  if (s.label != null) o.label = s.label
  o.kind = s.kind
  for (const k of ['min', 'max', 'default']) if (k in s) o[k] = s[k]
  if (s.step != null) o.step = s.step
  if ('options' in s) o.options = s.options
  return o
}

const cases = []
const ok = (name, page, header) => cases.push({ name, page, expect: { header } })
const err = (name, page, error) => cases.push({ name, page, expect: { error } })
const has = (name, page, errorContains) => cases.push({ name, page, expect: { errorContains } })

// --- headers that parse --------------------------------------------------------------------------------------
ok('the full header', line(glow), written({ ...glow, settings: glow.settings.map(flat) }))
ok('a bare header', '<!-- ovs-effect: {"title":"Plain","about":"","settings":[]} -->', written({ title: 'Plain', about: '' }))
ok('settings may be left out', '<!-- ovs-effect: {"title":"Plain","about":""} -->', written({ title: 'Plain', about: '' }))
ok(
  'only the first line of a whole page, after a byte order mark, with CRLF',
  `﻿  ${line(glow)}  \r\n<!doctype html>\n<!-- ovs-effect: {"title":"Second"} -->\n`,
  written({ ...glow, settings: glow.settings.map(flat) }),
)
ok('spaces inside the comment', `<!--   ovs-effect:   ${JSON.stringify({ title: 'Plain', about: '' })}   -->`, written({ title: 'Plain', about: '' }))
ok(
  'null optional fields are left out',
  one({ ...num({ step: null }), label: null }, { ko: null }),
  written({ ...glow, settings: [flat(num())], ko: null }),
)
ok(
  'unknown fields are ignored',
  line({ title: 'X', about: '', version: 2, settings: [{ ...toggle('soft'), extra: [1] }], ko: { title: '엑스', about: '', more: 1 } }),
  written({ title: 'X', about: '', settings: [flat(toggle('soft'))], ko: { title: '엑스', about: '' } }),
)
ok(
  'fractions and negative numbers',
  one(num({ min: -2.5, max: 10, default: 2.5, step: 0.5 })),
  written({ ...glow, settings: [flat(num({ min: -2.5, max: 10, default: 2.5, step: 0.5 }))], ko: null }),
)
{
  const many = Array.from({ length: 64 }, (_, i) => toggle(`s${i}`))
  ok('64 settings', over({ settings: many, ko: null }), written({ ...glow, settings: many.map(flat), ko: null }))
  const options = Array.from({ length: 64 }, (_, i) => `o${i}`)
  const c = choice({ options, default: 'o63' })
  ok('64 options', one(c), written({ ...glow, settings: [flat(c)], ko: null }))
  const t = '가'.repeat(80)
  ok('an 80-character Korean title', over({ title: t, ko: { title: t, about: '가'.repeat(400) } }), written({ ...glow, settings: glow.settings.map(flat), title: t, ko: { title: t, about: '가'.repeat(400), labels: {} } }))
  const names = ['mainColor', '_x', 'inner', 'outside', 'lengthScale', 'steps', 'smoothness', 'gl', 'GLx', 'a_b', 'x'.repeat(40)]
  const s = names.map(toggle)
  ok('names near GLSL words', over({ settings: s, ko: null }), written({ ...glow, settings: s.map(flat), ko: null }))
  const lab = { ...toggle('amount'), label: 'a'.repeat(400) }
  ok('a 400-character label', one(lab), written({ ...glow, settings: [flat(lab)], ko: null }))
}

// --- the first line ------------------------------------------------------------------------------------------
err('no header', '<!doctype html>', FIRST)
err('an empty page', '', FIRST)
err('the header on the second line', `<!doctype html>\n${line(glow)}`, FIRST)
err('another comment', '<!-- ovs-scene: {} -->', FIRST)
err('no end on the first line', '<!-- ovs-effect: {"title":"Glow","about":"","settings":[]}\n-->', `the effect header ends with --> on the page's first line: ${FORM}`)

// --- not JSON or not the header's shape (the wording after the prefix is the JSON reader's) --------------------
has('not JSON', '<!-- ovs-effect: {"title": -->', ['the effect header is not JSON (', `): ${FORM}`])
has('JSON with trailing text', '<!-- ovs-effect: {"title":"a","about":""} x -->', ['the effect header is not JSON ('])
has('a number out of range', one(num()).replace('"max":1', '"max":1e400'), ['the effect header is not JSON (number out of range'])
has('a number out of range in an unknown field', '<!-- ovs-effect: {"title":"a","about":"","x":[-1e999]} -->', ['the effect header is not JSON (number out of range'])
has('a lone surrogate in an unknown field', '<!-- ovs-effect: {"title":"a","about":"","x":"\\ud800"} -->', ['the effect header is not JSON ('])
has('a lone surrogate in the title', '<!-- ovs-effect: {"title":"\\udc00a","about":""} -->', ['the effect header is not JSON ('])
ok('a surrogate pair in the title', '<!-- ovs-effect: {"title":"\\ud83c\\udfac","about":""} -->', written({ title: '🎬', about: '' }))
ok('a key given twice keeps the last', '<!-- ovs-effect: {"title":"First","about":"","title":"Last"} -->', written({ title: 'Last', about: '' }))
ok('a large but finite number', one(num({ min: -1e300, max: 1e300 })), written({ ...glow, settings: [flat(num({ min: -1e300, max: 1e300 }))], ko: null }))
has('no title', '<!-- ovs-effect: {"about":"","settings":[]} -->', ['the effect header: ', 'missing field `title`'])
has('no about', '<!-- ovs-effect: {"title":"a"} -->', ['the effect header: ', 'missing field `about`'])
has('a title that is no string', over({ title: 1 }), ['the effect header: invalid type: integer `1`, expected a string'])
err('the header is an array', '<!-- ovs-effect: [] -->', `the effect header is a JSON object: ${FORM}`)
err('the header as a list of its fields', '<!-- ovs-effect: ["Glow","",[],false,null] -->', `the effect header is a JSON object: ${FORM}`)
err('the header is a string', '<!-- ovs-effect: "Glow" -->', `the effect header is a JSON object: ${FORM}`)
err('the Korean part as a list', over({ ko: ['글로우', '', {}] }), KO)
err('the Korean part as text', over({ ko: '글로우' }), KO)
has('a setting as a list', over({ settings: [['a', 'toggle', true]], ko: null }), ['the effect header: invalid type'])
has('labels as a list', over({ ko: { title: '글로우', about: '', labels: [['strength', '세기']] } }), ['the effect header: invalid type'])
has('settings null', over({ settings: null }), ['the effect header: invalid type: null'])
has('alpha null', over({ alpha: null }), ['the effect header: invalid type: null, expected a boolean'])
has('alpha a string', over({ alpha: 'yes' }), ['the effect header: invalid type: string "yes", expected a boolean'])
has('labels null', over({ ko: { title: '글로우', about: '', labels: null } }), ['the effect header: invalid type: null'])
has('a label that is no string', over({ ko: { title: '글로우', about: '', labels: { strength: 1 } } }), ['the effect header: invalid type: integer `1`, expected a string'])
has('a Korean part without a title', over({ ko: { about: '' } }), ['the effect header: ', 'missing field `title`'])
has('an unknown kind', one({ name: 'a', kind: 'slider', default: 1 }), ['the effect header: ', 'unknown variant `slider`'])
has('a setting without a kind', one({ name: 'a', default: 1 }), ['the effect header: ', 'missing field `kind`'])
has('a setting without a name', one({ kind: 'toggle', default: true }), ['the effect header: ', 'missing field `name`'])
has('a setting that is no object', over({ settings: [1], ko: null }), ['the effect header: invalid type'])
has('a number without max', one({ name: 'a', kind: 'number', min: 0, default: 0 }), ['the effect header: ', 'missing field `max`'])
has('a number given as text', one(num({ default: '1' })), ['the effect header: invalid type: string "1"'])
has('a toggle given as text', one({ name: 'a', kind: 'toggle', default: 'yes' }), ['the effect header: invalid type: string "yes", expected a boolean'])
has('a colour given as a number', one({ name: 'a', kind: 'color', default: 1 }), ['the effect header: invalid type: integer `1`, expected a string'])
has('options that are no strings', one(choice({ options: ['a', 2] })), ['the effect header: invalid type: integer `2`, expected a string'])
has('options null', one(choice({ options: null })), ['the effect header: invalid type: null'])
has('a step that is text', one(num({ step: 'x' })), ['the effect header: invalid type: string "x"'])

// --- titles and texts ----------------------------------------------------------------------------------------
err('an empty title', over({ title: '  ' }), "the effect header's title is empty")
err('a title of 81 characters', over({ title: 't'.repeat(81) }), "the effect header's title is longer than 80 characters")
err('an about of 401 characters', over({ about: 'a'.repeat(401) }), "the effect header's about is longer than 400 characters")
err('an empty Korean title', over({ ko: { title: '', about: '' } }), "the effect header's Korean title is empty")
err('a Korean title of 81 characters', over({ ko: { title: '가'.repeat(81), about: '' } }), "the effect header's Korean title is longer than 80 characters")
err('a Korean about of 401 characters', over({ ko: { title: '글로우', about: '가'.repeat(401) } }), "the effect header's Korean about is longer than 400 characters")
err(
  'a Korean label of 401 characters',
  over({ ko: { title: '글로우', about: '', labels: { strength: '가'.repeat(401) } } }),
  `the effect header's Korean label of "strength" is longer than 400 characters`,
)
err('a label of 401 characters', one({ ...toggle('amount'), label: 'a'.repeat(401) }), `the effect header's label of setting "amount" is longer than 400 characters`)
err('the title is checked before the settings', over({ title: '', settings: [toggle('main')] }), "the effect header's title is empty")

// --- setting names -------------------------------------------------------------------------------------------
err('65 settings', over({ settings: Array.from({ length: 65 }, (_, i) => toggle(`s${i}`)), ko: null }), 'the effect header lists 65 settings; at most 64')
for (const bad of ['2x', 'a-b', '', 'x'.repeat(41), 'é', 'a b']) {
  err(`the setting name ${JSON.stringify(bad)}`, one(toggle(bad)), `setting 0 (${JSON.stringify(bad)}): ${IDENT}`)
}
err('a name with a quote', one(toggle('a"b')), `setting 0 ("a\\"b"): ${IDENT}`)
err('a name with a backslash', one(toggle('a\\b')), `setting 0 ("a\\\\b"): ${IDENT}`)
err('a name with a new line', one(toggle('a\nb')), `setting 0 ("a\\nb"): ${IDENT}`)
err('a name with a tab', one(toggle('a\tb')), `setting 0 ("a\\tb"): ${IDENT}`)
err('a name with a control character', one(toggle('a\u0001b')), `setting 0 ("a\\u{1}b"): ${IDENT}`)
err('a Korean name', one(toggle('세기')), `setting 0 ("세기"): ${IDENT}`)
err('a name starting ovs_', one(toggle('ovs_time')), 'setting 0 ("ovs_time"): setting names starting ovs_ are reserved')
for (const bad of ['__proto__', 'constructor', 'prototype']) {
  err(`the setting name ${bad}`, one(toggle(bad)), `setting 0 ("${bad}"): setting names __proto__, constructor and prototype are reserved`)
}
for (const bad of ['main', 'float', 'int', 'bool', 'vec3', 'uniform', 'in', 'out', 'if', 'return', 'texture', 'sampler2D', 'precision', 'highp', 'discard', 'input', 'output', 'true', 'length', 'step', 'smooth', 'smoothstep', 'mix', 'sample', 'filter', 'common', 'texelFetch', 'dFdx', 'using']) {
  err(`the GLSL word ${bad}`, one(toggle(bad)), `setting 0 ("${bad}"): ${bad} is a GLSL word: the shader gets a uniform of each setting's name; choose another name`)
}
for (const bad of ['gl_FragColor', 'gl_x', 'GL_EXT_x', 'GL_']) {
  err(`the name ${bad}`, one(toggle(bad)), `setting 0 ("${bad}"): ${bad}: GLSL keeps names starting gl_ and GL_ for itself; choose another name`)
}
for (const bad of ['a__b', '__x', 'x__']) {
  err(`the name ${bad}`, one(toggle(bad)), `setting 0 ("${bad}"): ${bad}: GLSL keeps names with __ for itself; choose another name`)
}
err('the index of the setting', over({ settings: [toggle('soft'), toggle('length')], ko: null }), `setting 1 ("length"): length is a GLSL word: the shader gets a uniform of each setting's name; choose another name`)
err('a name listed twice', over({ settings: [toggle('a'), { ...toggle('a'), default: false }], ko: null }), 'setting "a" is listed twice: setting names are unique')
err(
  'a label is checked before a second listing',
  over({ settings: [toggle('a'), { ...toggle('a'), label: 'x'.repeat(401) }], ko: null }),
  `the effect header's label of setting "a" is longer than 400 characters`,
)
err('a second listing comes before a later bad name', over({ settings: [toggle('a'), toggle('a'), toggle('2x')], ko: null }), 'setting "a" is listed twice: setting names are unique')

// --- kinds ---------------------------------------------------------------------------------------------------
err('min more than max', one(num({ min: 2, max: 1, default: 1 })), 'setting "amount": min 2 is more than max 1')
err('a default above max', one(num({ default: 3 })), 'setting "amount": default 3 is outside 0..1')
err('a default below min', one(num({ min: 0.25, default: -1.5 })), 'setting "amount": default -1.5 is outside 0.25..1')
err('a step of 0', one(num({ step: 0 })), 'setting "amount": step must be more than 0')
err('a negative step', one(num({ step: -1 })), 'setting "amount": step must be more than 0')
err('min more than max is checked before the default', one(num({ min: 5, max: 1, default: 9 })), 'setting "amount": min 5 is more than max 1')
for (const bad of ['red', '#ff880', '#ff88000', '#gg0000', 'ff8800', '#FF880G']) {
  err(`the colour ${bad}`, one({ name: 'tint', kind: 'color', default: bad }), `setting "tint": default ${JSON.stringify(bad)} is not a colour #rrggbb`)
}
ok('an upper-case colour', one({ name: 'tint', kind: 'color', default: '#FF88aa' }), written({ ...glow, settings: [{ name: 'tint', kind: 'color', default: '#FF88aa' }], ko: null }))
err('no options', one(choice({ options: [], default: 'c' })), 'setting "mode": options must list at least one choice')
err('65 options', one(choice({ options: Array.from({ length: 65 }, (_, i) => `o${i}`), default: 'o0' })), 'setting "mode": 65 options; at most 64')
err('an option twice', one(choice({ options: ['a', 'b', 'a'] })), 'setting "mode": option "a" is listed twice: options are unique')
err('a default that is no option', one(choice({ default: 'c' })), 'setting "mode": default "c" is not one of its options ("a", "b")')
err('Korean options', one(choice({ options: ['밝게', '어둡게'], default: '보통' })), 'setting "mode": default "보통" is not one of its options ("밝게", "어둡게")')

// --- Korean labels -------------------------------------------------------------------------------------------
err('a Korean label naming no setting', over({ ko: { title: '글로우', about: '', labels: { strenght: '세기' } } }), 'the Korean label "strenght" names no setting of this effect')
err('a Korean label under a Korean name', over({ ko: { title: '글로우', about: '', labels: { 세기: '세기' } } }), 'the Korean label "세기" names no setting of this effect')
err('a Korean label named __proto__', over({ ko: { title: '글로우', about: '', labels: JSON.parse('{"__proto__":"x"}') } }), 'the Korean label "__proto__" names no setting of this effect')
err(
  'Korean label lengths are checked before their names',
  over({ ko: { title: '글로우', about: '', labels: { strenght: '세기', mode: '가'.repeat(401) } } }),
  `the effect header's Korean label of "mode" is longer than 400 characters`,
)

// --- spaces: Rust's White_Space (U+0085 is one, U+FEFF is not; only leading byte order marks are dropped) --------
ok('a title of U+FEFF is not empty', over({ title: '﻿', ko: null }), written({ ...glow, settings: glow.settings.map(flat), title: '﻿', ko: null }))
err('a title of U+0085 is empty', over({ title: '\u0085' }), "the effect header's title is empty")
err('a Korean title of U+0085 and U+3000 is empty', over({ ko: { title: '\u0085　', about: '' } }), "the effect header's Korean title is empty")
ok('U+0085 before the comment', `\u0085${line({ title: 'Plain', about: '' })}`, written({ title: 'Plain', about: '' }))
ok('U+2028 and U+3000 around the line', ` ${line({ title: 'Plain', about: '' })}　`, written({ title: 'Plain', about: '' }))
err('U+FEFF after the comment', `${line({ title: 'Plain', about: '' })}﻿`, `the effect header ends with --> on the page's first line: ${FORM}`)
ok('U+0085 around the JSON', '<!--\u0085ovs-effect:\u0085{"title":"Plain","about":""}\u0085-->', written({ title: 'Plain', about: '' }))

// --- numbers in messages: as JavaScript writes them --------------------------------------------------------------
err('a default of 1e21', one(num({ default: 1e21 })), 'setting "amount": default 1e+21 is outside 0..1')
err('a default of 1e-7', one(num({ min: 0.5, default: 1e-7 })), 'setting "amount": default 1e-7 is outside 0.5..1')
err('a default of 0.000001', one(num({ min: 0.5, default: 0.000001 })), 'setting "amount": default 0.000001 is outside 0.5..1')
err('a negative tiny default', one(num({ default: -1.5e-10 })), 'setting "amount": default -1.5e-10 is outside 0..1')
err('a min of 20 digits', one(num({ min: 123456789012345680000, max: 0, default: 0 })), 'setting "amount": min 123456789012345680000 is more than max 0')
err('a min of 1.5e300', one(num({ min: 1.5e300, max: 0, default: 0 })), 'setting "amount": min 1.5e+300 is more than max 0')
err('a default past 2^53', one(num({ default: 9007199254740993 })), 'setting "amount": default 9007199254740992 is outside 0..1')

// --- Korean label keys that JavaScript orders first (array indices) are refused first, the smallest named ---------
err('an index-like Korean label is named first', '<!-- ovs-effect: {"title":"G","about":"","ko":{"title":"지","about":"","labels":{"zz":"x","7":"y","3":"z"}}} -->', 'the Korean label "3" names no setting of this effect')
err('an index-like Korean label before a long one', `<!-- ovs-effect: {"title":"G","about":"","settings":[{"name":"strength","kind":"toggle","default":true}],"ko":{"title":"지","about":"","labels":{"strength":"${'가'.repeat(401)}","1":"x"}}} -->`, 'the Korean label "1" names no setting of this effect')
err('a key past the last index keeps its place', '<!-- ovs-effect: {"title":"G","about":"","ko":{"title":"지","about":"","labels":{"zz":"x","4294967295":"y"}}} -->', 'the Korean label "zz" names no setting of this effect')
err('a key with a leading zero keeps its place', '<!-- ovs-effect: {"title":"G","about":"","ko":{"title":"지","about":"","labels":{"zz":"x","01":"y"}}} -->', 'the Korean label "zz" names no setting of this effect')
err('the last index', '<!-- ovs-effect: {"title":"G","about":"","ko":{"title":"지","about":"","labels":{"zz":"x","4294967294":"y"}}} -->', 'the Korean label "4294967294" names no setting of this effect')

// --- nesting: serde_json reads at most 127 levels -----------------------------------------------------------------
ok('127 levels of JSON', `<!-- ovs-effect: {"title":"a","about":"","x":${'['.repeat(126)}${']'.repeat(126)}} -->`, written({ title: 'a', about: '' }))
has('128 levels of JSON', `<!-- ovs-effect: {"title":"a","about":"","x":${'['.repeat(127)}${']'.repeat(127)}} -->`, ['the effect header is not JSON (recursion limit exceeded'])
has('deep objects', `<!-- ovs-effect: {"title":"a","about":"","x":${'{"a":'.repeat(200)}1${'}'.repeat(200)}} -->`, ['the effect header is not JSON (recursion limit exceeded'])

// --- i18n: the same words for any language ------------------------------------------------------------------------
{
  const ja = { title: 'グロー', about: '明るい部分のまわりのやわらかい光。', labels: { strength: '強さ' } }
  const I18N = `the effect header's i18n is an object by language: {"ja": {"title": "...", "about": "...", "labels": {...}}}`
  const tag = (t) => `${JSON.stringify(t)} in the effect header's i18n is no language tag: ja, de, zh-Hant, pt-BR`
  const all = { ...glow, settings: glow.settings.map(flat) }
  ok('several languages beside the Korean', over({ i18n: { ja, 'zh-Hant': { title: '光暈', about: '' }, 'pt-BR': { title: 'Brilho', about: '', labels: {} } } }), written({ ...all, i18n: { ja, 'zh-Hant': { title: '光暈', about: '' }, 'pt-BR': { title: 'Brilho', about: '' } } }))
  ok('Korean in i18n', over({ ko: null, i18n: { ko: glow.ko } }), written({ ...all, ko: null, i18n: { ko: glow.ko } }))
  ok('no language in i18n', over({ i18n: {} }), written({ ...all, i18n: {} }))
  ok('i18n null is left out', over({ i18n: null }), written(all))
  err('i18n as a list', over({ i18n: [ja] }), I18N)
  err('i18n as text', over({ i18n: 'ja' }), I18N)
  err('a language of i18n as text', over({ i18n: { ja: 'グロー' } }), I18N)
  err('a language of i18n that is null', over({ i18n: { ja: null } }), I18N)
  has('a language without an about', over({ i18n: { ja: { title: 'グロー' } } }), ['the effect header: ', 'missing field `about`'])
  for (const bad of ['japanese', 'JA', 'j', 'zh_TW', 'ja-', '__proto__']) err(`the language tag ${bad}`, over({ i18n: JSON.parse(`{${JSON.stringify(bad)}:${JSON.stringify(ja)}}`) }), tag(bad))
  err('an index-like language tag is named first', '<!-- ovs-effect: {"title":"G","about":"","i18n":{"zz_":{"title":"a","about":""},"7":{"title":"a","about":""},"3":{"title":"a","about":""}}} -->', tag('3'))
  err('tags are checked before the words', over({ i18n: { ja: { title: '', about: '' }, JA: ja } }), tag('JA'))
  err('65 languages', over({ i18n: Object.fromEntries(Array.from({ length: 65 }, (_, i) => [`x${String.fromCharCode(97 + (i % 26))}${String.fromCharCode(97 + Math.floor(i / 26))}`, ja])) }), "the effect header's i18n lists 65 languages; at most 64")
  err('an empty title in a language', over({ i18n: { ja: { title: ' ', about: '' } } }), "the effect header's ja title is empty")
  err('a title of 81 characters in a language', over({ i18n: { ja: { title: 'グ'.repeat(81), about: '' } } }), "the effect header's ja title is longer than 80 characters")
  err('an about of 401 characters in a language', over({ i18n: { ja: { title: 'グ', about: 'グ'.repeat(401) } } }), "the effect header's ja about is longer than 400 characters")
  err('a label in a language naming no setting', over({ i18n: { 'pt-BR': { title: 'Brilho', about: '', labels: { strenght: 'Força' } } } }), 'the pt-BR label "strenght" names no setting of this effect')
  err('the Korean is checked before i18n', over({ ko: { title: '', about: '' }, i18n: { ja: { title: '', about: '' } } }), "the effect header's Korean title is empty")
}

const names = new Set()
for (const c of cases) {
  if (names.has(c.name)) throw new Error(`two cases named ${c.name}`)
  names.add(c.name)
}
writeFileSync(out, JSON.stringify(cases, null, 2) + '\n')
console.log(`${cases.length} cases`)
