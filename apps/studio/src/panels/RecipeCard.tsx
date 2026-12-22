// Show recipe (stage 3a, Decision 5): an asset's recipe card in the Media tab, in place of the list. The model and the
// version of each part, the add-ons and guides (with their maps), the prompt and the other settings, the seed, the
// size, what it ran on, the licence badge of what made it (`meta.made`), notes when a Make again may differ, and the
// actions: Make again, More like this, Change the prompt…, Copy as JSON.
import { useEffect, useRef, useState } from 'react'
import type { Asset } from '@ovs/project'
import { assetUrl, getMediaToken } from '../api'
import { plainError } from '../errors'
import { useT } from '../i18n'
import { formats } from '../i18n/format'
import { assetName } from '../media'
import { cardOf, changeThePrompt, formOf, makeAgain, type RecipeCard } from '../recipes'
import { useStudio } from '../store'
import { isLook, openSaveLook, useLooks } from '../looks'
import { isTechnique, openSaveTechnique, useTechniques } from '../techniques'
import { LicenceBadge } from '../ui/LicenceBadge'

const ENGINE: [keyof NonNullable<RecipeCard['engine']>, string][] = [
  ['ovs', 'OVS'],
  ['python', 'Python'],
  ['torch', 'torch'],
  ['diffusers', 'diffusers'],
  ['transformers', 'transformers'],
  ['cuda', 'CUDA'],
]

/** A setting's value as written: an asset by its file name (a pipeline's input names one as `{asset: id}`). */
function valueText(v: unknown, assets: Record<string, Asset> | undefined): string {
  if (v && typeof v === 'object' && !Array.isArray(v) && Object.keys(v).length === 1 && typeof (v as { asset?: unknown }).asset === 'string') {
    const id = (v as { asset: string }).asset
    return assets?.[id] ? assetName(assets[id]!) : id
  }
  if (typeof v === 'string' && assets?.[v]) return assetName(assets[v]!)
  if (typeof v === 'string' || typeof v === 'number' || typeof v === 'boolean') return String(v)
  return JSON.stringify(v)
}

export function RecipeCardView({ asset }: { asset: Asset }) {
  const t = useT()
  const m = t.recipe.card
  const assets = useStudio((s) => s.project?.assets)
  const looks = useLooks()
  const techniques = useTechniques()
  const [mt, setMt] = useState<string | null>(null)
  // A button's action being asked (no second post meanwhile).
  const [busy, setBusy] = useState(false)
  const backRef = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    void getMediaToken().then(setMt).catch(() => undefined)
    // Focus starts on Back; Back gives it to the picture in the list.
    backRef.current?.focus({ preventScroll: true })
  }, [])
  const back = () => {
    useStudio.setState({ recipeView: null })
    setTimeout(() => [...document.querySelectorAll<HTMLElement>('[data-testid=media-item]')].find((li) => li.dataset.asset === asset.id)?.focus())
  }
  const run = (f: () => Promise<void>) => {
    if (busy) return
    setBusy(true)
    void f().finally(() => setBusy(false))
  }
  const got = cardOf(asset)
  if (!('card' in got)) {
    return (
      <section role="region" aria-label={m.title} className="recipe-card">
        <div className="recipe-head">
          <button ref={backRef} type="button" className="recipe-back" onClick={back}>
            {m.back}
          </button>
        </div>
        <p className="muted">{t.recipe.why[got.why]}</p>
      </section>
    )
  }
  const { card, made } = got
  const label = made?.status ?? made?.label
  const { prompt, seed: _seed, ...rest } = card.inputs ?? {}
  const { guides, unknown } = formOf(card, made, assets)
  const loras = (card.addons ?? []).filter((a) => a.kind === 'lora')
  const variants = Object.entries(card.variants ?? {})
  const engine = ENGINE.flatMap(([k, name]) => (card.engine?.[k] ? [`${name} ${card.engine[k]}`] : []))
  const nameOf = (id: string) => (assets?.[id] ? assetName(assets[id]!) : id)
  const notes = [
    // A note this studio has no words for (a newer core's) is left out.
    ...(card.approximate && Object.hasOwn(m.approximate, card.approximate) ? [m.approximate[card.approximate]] : []),
    ...Object.entries(card.notExact ?? {}).map(([part, wanted]) => m.notExact(part, wanted, card.variants?.[part] ?? '?')),
    ...(card.from ? [m.from(nameOf(card.from.asset))] : []),
    ...unknown.map((id) => m.guideUnknown(id)),
    ...(card.look?.note === 'pinnedVersionGone' ? [t.looks.notes.versionGone] : []),
    ...(card.look?.without?.length ? [t.looks.cardWithout(formats().list(card.look.without))] : []),
    ...(card.technique?.note === 'versionGone' ? [t.techniques.cardVersionGone] : []),
    ...(card.technique?.note === 'pinnedVersionGone' ? [t.techniques.cardPinnedGone] : []),
    ...(card.technique?.without?.length ? [t.techniques.cardWithout(formats().list(card.technique.without))] : []),
  ]
  const pipeline = card.pipeline
  const techniqueName = card.technique ? (techniques?.filter(isTechnique).find((x) => x.id === card.technique!.id)?.name ?? card.modelName) : null
  const modelName = (id: string) => made?.models?.find((x) => x?.id === id)?.name ?? id
  const lookName = card.look ? (looks?.filter(isLook).find((l) => l.id === card.look!.id)?.name ?? card.look.id) : null
  const copy = () => {
    void navigator.clipboard
      ?.writeText(JSON.stringify(card, null, 2))
      .then(() => useStudio.getState().showToast(t.recipe.copied))
      .catch((e: unknown) => useStudio.getState().showToast(plainError(e, t)))
  }

  return (
    <section role="region" aria-label={m.title} className="recipe-card">
      <div className="recipe-head">
        <button ref={backRef} type="button" className="recipe-back" onClick={back}>
          {m.back}
        </button>
      </div>
      <div className="recipe-top">
        {mt && asset.kind === 'image' && <img className="recipe-picture" alt="" src={`${assetUrl(asset.id, 'original', mt)}&v=${encodeURIComponent(asset.path)}`} />}
        <div className="recipe-title">
          <h3>{assetName(asset)}</h3>
          <span className="muted">{m.title}</span>
        </div>
      </div>
      {notes.length > 0 && (
        <ul className="recipe-notes">
          {notes.map((n) => (
            <li key={n}>{n}</li>
          ))}
        </ul>
      )}
      <dl className="recipe-facts">
        <dt>{pipeline ? t.techniques.cardPipeline : m.model}</dt>
        <dd className="recipe-model">
          <span>{card.modelName}</span>
          {label && <LicenceBadge label={label} />}
        </dd>
        {card.look && lookName && (
          <>
            <dt>{t.looks.cardLook}</dt>
            <dd>{t.looks.cardLookOf(lookName, card.look.version)}</dd>
          </>
        )}
        {card.technique && techniqueName && (
          <>
            <dt>{t.techniques.cardTechnique}</dt>
            <dd>{t.techniques.cardTechniqueOf(techniqueName, card.technique.version)}</dd>
          </>
        )}
        {pipeline && pipeline.steps.length > 0 && (
          <>
            <dt>{t.techniques.steps}</dt>
            <dd>
              <ol aria-label={t.techniques.steps} className="recipe-list recipe-steps">
                {pipeline.steps.map((st, i) => (
                  <li key={`${st.model}-${i}`}>
                    <span>{modelName(st.model)}</span>
                    {Object.entries(st.variants ?? {}).map(([part, v]) => (
                      <span key={part} className="recipe-pill">
                        {part} <b>{v}</b>
                      </span>
                    ))}
                    {st.notExact && <span className="muted"> · {t.techniques.stepNotExact(formats().list(Object.entries(st.notExact).map(([part, v]) => `${part} ${v}`)))}</span>}
                  </li>
                ))}
              </ol>
            </dd>
          </>
        )}
        {pipeline && pipeline.addons.length > 0 && (
          <>
            <dt>{m.addons}</dt>
            <dd className="recipe-pills">
              {pipeline.addons.map((a) => (
                <span key={a.id} className="recipe-pill">
                  {made?.addons?.find((x) => x.id === a.id)?.name ?? a.id}
                </span>
              ))}
            </dd>
          </>
        )}
        {variants.length > 0 && (
          <>
            <dt>{m.parts}</dt>
            <dd className="recipe-pills">
              {variants.map(([part, v]) => (
                <span key={part} className="recipe-pill">
                  {part} <b>{v}</b>
                </span>
              ))}
            </dd>
          </>
        )}
        {loras.length > 0 && (
          <>
            <dt>{m.addons}</dt>
            <dd>
              <ul className="recipe-list">
                {loras.map((a) => (
                  <li key={a.id}>
                    {made?.addons?.find((x) => x.id === a.id)?.name ?? a.id} <span className="muted">· {m.strength(a.strength)}</span>
                  </li>
                ))}
              </ul>
            </dd>
          </>
        )}
        {guides.length > 0 && (
          <>
            <dt>{m.guides}</dt>
            <dd>
              <ul className="recipe-list recipe-guides">
                {guides.map((g, i) => {
                  const kind = t.generate.guides.kinds[g.kind]
                  return (
                    <li key={`${g.map}-${i}`}>
                      {mt && g.map && assets?.[g.map] ? (
                        <img className="gen-guide-thumb" alt={kind} src={`${assetUrl(g.map, 'original', mt)}&v=${encodeURIComponent(assets[g.map]!.path)}`} />
                      ) : null}
                      <span>
                        {kind} <span className="muted">· {m.strength(g.strength ?? 0)}</span>
                      </span>
                    </li>
                  )
                })}
              </ul>
            </dd>
          </>
        )}
        {typeof prompt === 'string' && prompt && (
          <>
            <dt>{m.prompt}</dt>
            <dd className="recipe-prompt">{prompt}</dd>
          </>
        )}
        {Object.keys(rest).length > 0 && (
          <>
            <dt>{m.inputs}</dt>
            <dd className="recipe-pills">
              {Object.entries(rest).map(([k, v]) => (
                <span key={k} className="recipe-pill">
                  {k} <b>{valueText(v, assets)}</b>
                </span>
              ))}
            </dd>
          </>
        )}
        {card.seed !== undefined && (
          <>
            <dt>{m.seed}</dt>
            <dd className="recipe-mono">{card.seed}</dd>
          </>
        )}
        {card.size && (
          <>
            <dt>{m.size}</dt>
            <dd>{m.sizeOf(card.size.width, card.size.height)}</dd>
          </>
        )}
        {engine.length > 0 && (
          <>
            <dt>{m.engine}</dt>
            <dd className="recipe-mono">{engine.join(' · ')}</dd>
          </>
        )}
        {card.gpu && (
          <>
            <dt>{m.gpu}</dt>
            <dd>{card.gpu}</dd>
          </>
        )}
        {card.familyVersion && (
          <>
            <dt>{m.modelCode}</dt>
            <dd className="recipe-mono">{card.familyVersion}</dd>
          </>
        )}
        {card.at !== undefined && (
          <>
            <dt>{m.at}</dt>
            <dd>{formats().dateTime(card.at)}</dd>
          </>
        )}
      </dl>
      {pipeline && (
        <details className="recipe-code">
          <summary>{t.techniques.code}</summary>
          <p className="gen-hint">{t.techniques.codeNote}</p>
          <pre className="code-view" tabIndex={0} aria-label={t.techniques.codeOfRow(card.modelName)}>
            {pipeline.code}
          </pre>
        </details>
      )}
      <div className="recipe-actions">
        <button type="button" className="primary" disabled={busy} onClick={() => run(() => makeAgain(asset.id, 'exact'))}>
          {t.recipe.makeAgain}
        </button>
        <button type="button" disabled={busy} onClick={() => run(() => makeAgain(asset.id, 'more'))}>
          {t.recipe.card.more}
        </button>
        {(!pipeline || card.technique) && (
          <button type="button" disabled={busy} onClick={() => run(() => changeThePrompt(asset.id))}>
            {pipeline ? t.recipe.card.editInputs : t.recipe.card.change}
          </button>
        )}
        {pipeline ? (
          <button type="button" onClick={() => openSaveTechnique(asset.id)}>
            {t.techniques.saveOk}
          </button>
        ) : (
          <button type="button" onClick={() => openSaveLook(asset.id)}>
            {t.looks.saveOk}
          </button>
        )}
        <button type="button" onClick={copy}>
          {m.copy}
        </button>
      </div>
    </section>
  )
}
