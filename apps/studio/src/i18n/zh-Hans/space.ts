// 简体中文: a space between Chinese and Latin letters or digits, where a name or a number is put into a sentence. The name can
// be either, so `z` looks at what stands on both sides: z`${agent}想要录制` → "Codex 想要录制", "智能体想要录制".
const HAN = /[\u3400-\u9fff]/
const LATIN = /[A-Za-z0-9]/

const join = (a: string, b: string): string => {
  const [end, start] = [a.at(-1) ?? '', b[0] ?? '']
  return (HAN.test(end) && LATIN.test(start)) || ((LATIN.test(end) || end === '%') && HAN.test(start)) ? `${a} ${b}` : a + b
}

export const z = (text: TemplateStringsArray, ...values: (string | number)[]): string =>
  values.reduce<string>((out, v, i) => join(join(out, String(v)), text[i + 1]!), text[0]!)
